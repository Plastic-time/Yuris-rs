use super::*;
use std::io::Cursor;

fn samples(bytes: &[u8]) -> Vec<i16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect()
}
fn buffer(mixer: &mut AudioMixer, id: &[u8], channels: u16, pcm: &[i16]) {
    mixer.create(id, 1000, channels, 16, pcm.len() * 2).unwrap();
    let bytes = pcm.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>();
    mixer.write(id, 0, &bytes).unwrap();
    mixer.play(id);
}

#[test]
fn stereo_sum_clips_after_adding_and_mono_duplicates_to_both_channels() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    buffer(&mut mixer, b"stereo", 2, &[30001, -28003, 1007, -2011]);
    buffer(&mut mixer, b"mono", 1, &[4001, -5003]);
    let mut output = Vec::new();
    mixer.interval(2, 2).unwrap();
    mixer.advance(2, &mut output).unwrap();
    assert_eq!(samples(&output), [32767, -24002, -3996, -7014]);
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
    assert_eq!(samples(&output), [-32768, 0, 0, 0, 32512, 0]);
}

#[test]
fn a_new_ring_is_silent() {
    for bits in [8, 16, 24, 32] {
        for rate in [100, 200_000] {
            let mut mixer = AudioMixer::new(1000).unwrap();
            mixer.create(b"x", rate, 2, bits, 24).unwrap();
            mixer.play(b"x");
            let mut output = Vec::new();
            mixer.interval(4, 4).unwrap();
            mixer.advance(4, &mut output).unwrap();
            assert_eq!(samples(&output), [0; 8], "{bits}");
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
        assert_eq!(samples(&output), [0x1235, -0x1268, -32768, 32767], "{bits}");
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
    assert_eq!(
        samples(&output)
            .iter()
            .step_by(2)
            .copied()
            .collect::<Vec<_>>(),
        [1000, 2000, 3000, 1000, -1000, -2000, -3000, -1000]
    );
    assert_eq!(mixer.cursor(b"x"), Some((0, 0)));
}

#[test]
fn odd_rate_ticks_and_partial_frame_writes_match_one_continuous_interval() {
    let render = |ticks: &[i64]| {
        let mut mixer = AudioMixer::new(44100).unwrap();
        mixer.create(b"x", 32003, 2, 16, 12).unwrap();
        // The second write starts inside a 16-bit sample, as an unaligned
        // native half-ring or source interval can do.
        mixer.write(b"x", 0, &[0x35, 0x12, 0x98]).unwrap();
        mixer
            .write(b"x", 3, &[0xed, 7, 0, 0xf5, 0xff, 3, 0x80, 0xfc, 0x7f])
            .unwrap();
        mixer.play(b"x");
        assert!(mixer.frequency(b"x", 32089));
        let mut output = Vec::new();
        mixer.interval(23, 23).unwrap();
        for &tick in ticks {
            mixer.advance(tick, &mut output).unwrap();
        }
        (output, mixer.cursor(b"x"))
    };
    assert_eq!(render(&[23]), render(&[1, 3, 7, 11, 20, 23]));
    assert_eq!(render(&[23]).0.len(), 1015 * 4);
    // 23*32089=738047 thousandths of a frame. Ring period=3 frames.
    assert_eq!(render(&[23]).1, Some((0, 47)));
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
    assert_eq!(samples(&output), [3007, 3007, 4009, 4009]);
    mixer.stop(b"x");
    mixer.interval(7, 5).unwrap();
    mixer.advance(7, &mut output).unwrap();
    assert_eq!(output.len(), 20);
    assert_eq!(&output[8..], [0; 12]);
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
    // Q30: round_even(.01*2^30)=10737418, (.1*2^30)=107374182.
    // The final signed products truncate toward zero.
    assert_eq!(samples(&output), [299, -1999]);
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
    buffer(&mut mixer, b"x", 1, &[1009; 4]);
    let mut output = Vec::new();
    for (interval, ticks) in [((10, 10), &[7, 10][..]), ((15, 15), &[11, 15])] {
        mixer.interval(interval.0, interval.1).unwrap();
        for &tick in ticks {
            mixer.advance(tick, &mut output).unwrap();
            // 1009 up to 7 ms, 1010 up to 10 ms, 1011 up to 11 ms.
            let next = samples(&output).last().unwrap() + 1;
            mixer.write(b"x", 0, &next.to_le_bytes().repeat(4)).unwrap();
        }
    }
    // 7*44.1=308.7, 10*44.1=441, 11*44.1=485.1, 15*44.1=661.5.
    let mut expected = vec![1009i16; 309 * 2];
    expected.extend([1010; (441 - 309) * 2]);
    expected.extend([1011; (486 - 441) * 2]);
    expected.extend([1012; (662 - 486) * 2]);
    assert!(samples(&output) == expected, "{}", output.len() / 4);
}

#[test]
fn the_first_frame_after_play_or_resume_cannot_interpolate_before_it() {
    let mut mixer = AudioMixer::new(44100).unwrap();
    let mut output = Vec::new();
    mixer.interval(22, 22).unwrap();
    mixer.advance(22, &mut output).unwrap();
    assert_eq!(output, vec![0; 971 * 4]);
    mixer.create(b"x", 44100, 1, 16, 2048).unwrap();
    mixer
        .write(b"x", 0, &1001i16.to_le_bytes().repeat(512))
        .unwrap();
    mixer.play(b"x");
    mixer.interval(23, 23).unwrap();
    mixer.advance(23, &mut output).unwrap();
    assert!(samples(&output[971 * 4..]).iter().all(|&s| s == 1001));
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
    assert!(samples(&output[1059 * 4..]).iter().all(|&s| s == 2003));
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
    assert_eq!(
        samples(&output),
        [1000, 1000, 2000, 2000, 0, 3000, 0, -1000]
    );
    assert!(mixer.volume(b"x", -10000));
    mixer.interval(5, 5).unwrap();
    mixer.advance(5, &mut output).unwrap();
    assert_eq!(&output[16..], [0; 4]);
    assert!(mixer.volume(b"x", 0));
    assert!(mixer.pan(b"x", -10000));
    mixer.interval(6, 6).unwrap();
    mixer.advance(6, &mut output).unwrap();
    assert_eq!(samples(&output[20..]), [1000, 0]);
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
    assert_eq!(output, [0; 800]);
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
    assert!(AudioMixer::new(0).is_err());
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
    for (pan, expected) in [(-600, [10000, 5011]), (600, [5011, 10000])] {
        let mut mixer = AudioMixer::new(1000).unwrap();
        buffer(&mut mixer, b"pan", 1, &[10000]);
        assert!(mixer.pan(b"pan", pan));
        let mut output = Vec::new();
        mixer.interval(1, 1).unwrap();
        mixer.advance(1, &mut output).unwrap();
        assert_eq!(samples(&output), expected);
        let mut mixer = AudioMixer::new(1000).unwrap();
        buffer(&mut mixer, b"volume", 1, &[10000]);
        assert!(mixer.volume(b"volume", -600));
        let mut output = Vec::new();
        mixer.interval(1, 1).unwrap();
        mixer.advance(1, &mut output).unwrap();
        assert_eq!(samples(&output), [5011, 5011]);
    }
}

#[test]
fn game_time_without_audio_time_repeats_the_current_frame() {
    let mut mixer = AudioMixer::new(44100).unwrap();
    buffer(&mut mixer, b"x", 1, &[100, 200, 300, 400]);
    let mut output = Vec::new();
    mixer.interval(2, 2).unwrap();
    mixer.advance(2, &mut output).unwrap();
    assert_eq!(output.len(), 89 * 4);
    output.clear();
    mixer.interval(2, 9).unwrap();
    mixer.advance(2, &mut output).unwrap();
    assert_eq!(output.len(), (397 - 89) * 4);
    assert!(samples(&output).iter().all(|&sample| sample == 300));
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
    let render = |ticks: &[i64]| {
        let mut mixer = AudioMixer::new(44100).unwrap();
        let pcm: Vec<i16> = (0..997).map(|i| (i * 61 % 5003) as i16).collect();
        buffer(&mut mixer, b"x", 1, &pcm);
        assert!(mixer.frequency(b"x", 44089));
        let mut output = Vec::new();
        mixer.interval(200, 200).unwrap();
        for &tick in ticks {
            mixer.advance(tick, &mut output).unwrap();
        }
        output
    };
    let whole = render(&[200]);
    assert_eq!(whole.len(), 8820 * 4);
    let ticks: Vec<_> = (1..=200).collect();
    assert!(whole == render(&ticks));
}

#[test]
fn gains_are_rounded_and_a_voice_is_truncated_once() {
    for db in -9999..=0 {
        let exact = 10f64.powf(f64::from(db) / 2000.0) * (1u64 << 30) as f64;
        assert!((attenuation(db) as f64 - exact).abs() <= 0.5, "{db}");
    }
    // 213.5 * 10^-0.3 = 107.003. Truncating 213.5 first would give 106.
    let mut mixer = AudioMixer::new(2000).unwrap();
    buffer(&mut mixer, b"x", 1, &[213, 214]);
    assert!(mixer.volume(b"x", -600));
    let mut output = Vec::new();
    mixer.interval(1, 1).unwrap();
    mixer.advance(1, &mut output).unwrap();
    assert_eq!(samples(&output), [106, 106, 107, 107]);
    assert!(mixer.advance(0, &mut output).is_err());
    assert_eq!(mixer.cursor(b"x"), Some((2, 0)));
}
