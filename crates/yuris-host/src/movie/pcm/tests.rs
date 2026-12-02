use super::*;

fn packet(rate: u32, channels: u16, samples: Vec<f32>, pts: MediaTime) -> AudioBlock {
    AudioBlock {
        sample_rate: rate,
        channels,
        samples,
        offset: 0,
        timing: FrameTiming {
            pts,
            ..FrameTiming::default()
        },
        damaged: false,
    }
}
fn decode(mut input: impl Iterator<Item = AudioBlock>) -> Vec<AudioBlock> {
    let mut pcm = MoviePcm::new(input.next().unwrap()).unwrap();
    let mut out = Vec::new();
    while let Some(block) = pcm.next_block(|| Ok(input.next())).unwrap() {
        out.push(block);
    }
    out
}

#[test]
fn raw_movie_peaks_are_clipped_before_sinc_and_only_the_first_two_channels_are_used() {
    for rate in [32000, 44100, 48000] {
        let source = packet(
            rate,
            3,
            (0..1000).flat_map(|_| [-1.4, 1.4, 0.7]).collect(),
            MediaTime::default(),
        );
        let out: Vec<_> = decode(std::iter::once(source))
            .into_iter()
            .flat_map(|b| b.samples)
            .collect();
        for frame in out.as_chunks::<2>().0.iter().skip(100).take(500) {
            assert!(
                (frame[0] + 1.0).abs() < 0.0001 && (frame[1] - 1.0).abs() < 0.0001,
                "rate={rate}: {frame:?}"
            );
        }
    }
}

#[test]
fn movie_resampling_matches_the_existing_mixer_at_all_layer_two_sample_rates() {
    for rate in [32000, 44100, 48000] {
        let frames = rate as usize / 10;
        let raw: Vec<i16> = (0..frames)
            .map(|i| (((i * 7919) % 20000) as i16) - 10000)
            .collect();
        let source = packet(
            rate,
            1,
            raw.iter().map(|s| f32::from(*s) / 32768.0).collect(),
            MediaTime::default(),
        );
        let actual = decode(std::iter::once(source));
        let actual: Vec<_> = actual
            .iter()
            .flat_map(|b| b.samples.as_chunks::<2>().0.iter().copied())
            .collect();
        let mut mixer = crate::AudioMixer::new(OUTPUT_RATE).unwrap();
        mixer
            .create(b"reference", rate, 1, 16, rate as usize * 2)
            .unwrap();
        let bytes: Vec<_> = raw.iter().flat_map(|s| s.to_le_bytes()).collect();
        mixer.write(b"reference", 0, &bytes).unwrap();
        mixer.play(b"reference");
        let mut expected = Vec::new();
        mixer.interval(100, 100).unwrap();
        mixer.advance(100, &mut expected).unwrap();
        assert_eq!(actual.len(), expected.len());
        for (at, (a, b)) in actual.iter().zip(expected).enumerate() {
            assert!(
                (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6,
                "rate={rate} sample={at}: {a:?} {b:?}"
            );
        }
    }
}

#[test]
fn source_packet_boundaries_preserve_filter_history_and_exact_output_time() {
    for rate in [32000, 44100, 48000] {
        let values: Vec<_> = (0..5000).map(|i| (i as f32 * 0.093).sin() * 0.4).collect();
        let reference = decode(std::iter::once(packet(
            rate,
            1,
            values.clone(),
            MediaTime::new(3, 10).unwrap(),
        )));
        let mut at = 0;
        let packets: Vec<_> = [1, 7, 1152, 13, 2000, 1827]
            .into_iter()
            .map(|length| {
                let start = MediaTime::new(3, 10)
                    .unwrap()
                    .add_units(at as i64, u64::from(rate))
                    .unwrap();
                let block = packet(rate, 1, values[at..at + length].to_vec(), start);
                at += length;
                block
            })
            .collect();
        let actual = decode(packets.into_iter());
        assert_eq!(
            actual.iter().flat_map(|b| &b.samples).collect::<Vec<_>>(),
            reference
                .iter()
                .flat_map(|b| &b.samples)
                .collect::<Vec<_>>()
        );
        let mut frames = 0;
        for block in actual {
            assert_eq!(
                block.timing.pts,
                MediaTime::new(3, 10)
                    .unwrap()
                    .add_units(frames, u64::from(OUTPUT_RATE))
                    .unwrap()
            );
            frames += (block.samples.len() / 2) as i64;
        }
        assert_eq!(
            frames,
            (5000 * u64::from(OUTPUT_RATE)).div_ceil(u64::from(rate)) as i64
        );
    }
}

#[test]
fn gaps_and_rate_changes_keep_their_pts_and_do_not_fill_the_gap_with_old_pcm() {
    let blocks = [
        packet(44100, 1, vec![1.4; 441], MediaTime::new(1, 10).unwrap()),
        packet(48000, 2, vec![-0.2; 960], MediaTime::new(3, 10).unwrap()),
    ];
    let result = decode(blocks.into_iter());
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].timing.pts, MediaTime::new(1, 10).unwrap());
    assert_eq!(result[1].timing.pts, MediaTime::new(3, 10).unwrap());
    assert_eq!(result[0].samples, vec![1.0; 882]);
    assert!(result[1].samples.iter().all(|s| *s < 0.0));
    assert_eq!(result[1].samples.len(), 882);
}

#[test]
fn resampling_rejects_oversized_input_and_kernel_before_allocation() {
    assert!(MoviePcm::new(packet(u32::MAX, 1, vec![0.0], MediaTime::default())).is_err());
    assert!(MoviePcm::new(packet(48000, 0, vec![0.0], MediaTime::default())).is_err());
    assert!(MoviePcm::new(packet(48000, 2, vec![0.0], MediaTime::default())).is_err());
    assert!(
        MoviePcm::new(packet(
            48000,
            1,
            vec![0.0; MAX_BLOCK / 4 + 1],
            MediaTime::default()
        ))
        .is_err()
    );
}

#[test]
fn timestamps_rounded_to_milliseconds_neither_drop_nor_insert_samples() {
    for rate in [44100, 48000] {
        let blocks = (0..200).map(|n| {
            let ms = n * 2048 * 1000 / i64::from(rate) + [0, 1, -1][n as usize % 3];
            packet(rate, 1, vec![0.5; 2048], MediaTime::new(ms, 1000).unwrap())
        });
        let result = decode(blocks);
        let frames: usize = result.iter().map(|b| b.samples.len() / 2).sum();
        let expected = 200 * 2048 * 44100_i64 / i64::from(rate);
        assert!(frames.abs_diff(expected as usize) <= 1, "{rate}: {frames}");
        for pair in result.windows(2) {
            let next = pair[0]
                .timing
                .pts
                .add_units((pair[0].samples.len() / 2) as i64, 44100)
                .unwrap();
            assert_eq!(next, pair[1].timing.pts);
        }
    }
}

#[test]
fn a_real_displacement_moves_the_sound_to_its_time() {
    for ms in [19, 21] {
        let blocks = [
            packet(44100, 1, vec![0.5; 441], MediaTime::default()),
            packet(
                44100,
                1,
                vec![0.5; 441],
                MediaTime::new(10 + ms, 1000).unwrap(),
            ),
        ];
        let result = decode(blocks.into_iter());
        let expected = if ms == 19 { 10 } else { 10 + ms };
        assert_eq!(
            result[1].timing.pts,
            MediaTime::new(expected, 1000).unwrap()
        );
    }
}
