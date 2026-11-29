use super::*;

#[test]
fn native_fade_truncates_twice_and_finishes_by_slope_comparison() {
    let mut node = Node::new();
    node.volume = 7;
    node.set_fade(100, 7, 173, 11, 2).unwrap();
    assert_eq!(node.slope, 15453);
    node.fade(105, 555);
    assert_eq!((node.volume, node.state), (82, 2));
    node.fade(111, 555);
    assert_eq!((node.volume, node.state), (172, 2));
    node.fade(112, 555);
    assert_eq!((node.volume, node.state), (173, 3));

    let mut rising = Node::new();
    rising.volume = 0;
    rising.set_fade(0, 0, 1, 5000, 2).unwrap();
    rising.fade(5000, 555);
    assert_eq!((rising.slope, rising.volume, rising.state), (0, 0, 2));
    let mut falling = Node::new();
    falling.volume = 1;
    falling.set_fade(0, 1, 0, 5000, 2).unwrap();
    falling.fade(1, 555);
    assert_eq!((falling.slope, falling.volume, falling.state), (0, 0, 3));
}

#[test]
fn native_fade_completion_stamp_zero_and_clock_wrap_remain_distinct() {
    let mut node = Node::new();
    node.volume = 1;
    node.set_fade(0, 1, 1, 0, 2).unwrap();
    node.fade(0, 555);
    assert_eq!((node.volume, node.state), (1, 2));
    node.fade(1, 555);
    assert_eq!((node.volume, node.state), (1, 3));

    node.volume = 7;
    node.set_fade(i64::from(u32::MAX) - 3, 7, 173, 11, 2)
        .unwrap();
    node.fade(i64::from(u32::MAX) + 2, 555);
    assert_eq!(node.volume, 82);
    let previous = node.volume;
    node.fade(i64::from(u32::MAX) - 8, 555);
    assert_eq!(
        node.volume, previous,
        "negative elapsed in state2 skips the calculation"
    );
}

#[test]
fn native_fade_uses_wrapping_i32_math_and_returns_division_fault() {
    let mut node = Node::new();
    node.volume = 0;
    assert!(matches!(
        node.set_fade(0, 0, 2_097_152, -1, 2),
        Err(Fault::Invalid("sound fade division"))
    ));
    node.volume = 7;
    node.set_fade(0, 7, 173, 11, 2).unwrap();
    node.fade(200_000, 555);
    // 3,090,600,000 wraps to -1,204,367,296; trunc0(/1024)+7.
    assert_eq!(node.volume, -1_176_132);
    assert_eq!(node.state, 2);
}

#[test]
fn standalone_volume_keeps_an_existing_fades_origin_slope_and_timestamp() {
    let mut node = Node::new();
    node.volume = 7;
    node.set_fade(100, 7, 173, 11, 2).unwrap();
    node.fade(105, 555);
    node.volume = 73;
    node.target = 73;
    node.reference = 73;
    assert_eq!(
        (node.origin, node.slope, node.fade_start, node.state),
        (7, 15453, 100, 2)
    );
    node.fade(106, 555);
    assert_eq!((node.volume, node.state), (73, 3));
}

#[test]
fn native_fade_out_resets_only_modern_versions() {
    for version in [247, 290, 481, 500, 555] {
        let mut node = Node::new();
        node.volume = 173;
        node.reference = 73;
        node.set_fade(0, 173, 0, 11, 4).unwrap();
        node.fade(20, version);
        assert_eq!(node.state, 0);
        assert_eq!(
            (node.volume, node.target, node.reference),
            if version <= 290 {
                (0, 0, 73)
            } else {
                (256, 256, 256)
            },
            "{version}"
        );
    }
}

#[test]
fn each_native_queue_reserves_the_full_marker_slot() {
    for (version, capacity) in [
        (247, 256),
        (290, 2048),
        (481, 1024),
        (500, 1024),
        (555, 1024),
    ] {
        let mut runtime = Runtime::new(version, false).unwrap();
        for _ in 0..capacity - 1 {
            runtime.enqueue(b"voice", Operation::Volume(73)).unwrap();
        }
        assert!(
            matches!(
                runtime.enqueue(b"voice", Operation::Volume(73)),
                Err(Fault::Invalid("sound queue full"))
            ),
            "{version}"
        );
    }
}

fn wave(frames: u64) -> Node {
    let mut node = Node::new();
    node.file = SoundFile {
        name: b"tone".to_vec(),
        file_type: 2,
        codec: 0,
        channels: 1,
        bits_per_sample: 16,
        sample_rate: 1000,
        frames,
        total_ms: frames as i64,
    };
    node.end = frames as i32;
    node.state = 3;
    node.buffer = true;
    node
}

#[test]
fn a_loop_seeks_like_a_start_and_resets_restart_only_from_481() {
    for version in [247, 290, 481, 500, 555] {
        for (restart, old, new) in [
            (0, 0, 0),
            (489, 489, 489),
            (499, 499, 499),
            // At or beyond TOTALTIME: 10 ms before it.
            (500, 490, 0),
            (700, 490, 0),
        ] {
            let mut node = wave(500);
            node.restart = restart;
            node.seek(0);
            node.prefill(version).unwrap();
            let modern = version >= 481;
            let source = if modern { new } else { old };
            // 481 and 555 fill 500 ms, so their first half ends at the seam.
            node.fill_half(version, node.ring_bytes(version) / 2)
                .unwrap();
            assert_eq!(
                node.pcm.source_at(1000),
                Some(Some(2 * source)),
                "{version}/{restart}"
            );
            assert_eq!(
                node.restart,
                if modern { new as i32 } else { restart },
                "{version}/{restart}"
            );
        }
        // START uses the same seek.
        for (start, source) in [(499, 499), (500, 490), (700, 490)] {
            let mut node = wave(500);
            node.seek(start);
            assert_eq!(node.time(), source);
            assert_eq!(node.decoder_position, 2 * source);
        }
    }
}

#[test]
fn an_own_pause_stops_refills() {
    for version in [290, 481, 500, 555] {
        for paused in [false, true] {
            let mut node = wave(500);
            node.decoder_loops = 9;
            node.prefill(version).unwrap();
            let loops = node.decoder_loops;
            node.paused = paused;
            node.refill(version).unwrap();
            assert_eq!(node.decoder_loops == loops, paused, "{version}");
        }
    }
}
