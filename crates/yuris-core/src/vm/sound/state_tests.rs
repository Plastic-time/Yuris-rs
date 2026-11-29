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
fn a_pass_ends_where_the_unaligned_time_reaches_end() {
    for version in [247, 290, 481, 500, 555] {
        let mut node = wave(5000);
        node.file.sample_rate = 11025;
        node.file.total_ms = 453;
        node.end = 453;
        // 140 ms are byte 3087 and END is byte 9988. The decoder starts at
        // byte 3086, and its last read has 2804 of the remaining 2805 bytes.
        node.seek(140);
        assert_eq!(node.position, 3087);
        node.prefill(version).unwrap();
        assert_eq!(node.pcm.source_at(0), Some(Some(3086)));
        assert_eq!(node.pcm.source_at(6899), Some(Some(9985)));
        assert_eq!(node.pcm.source_at(6900), Some(Some(0)));
    }
}

#[test]
fn a_loop_that_cannot_read_anything_is_a_fault() {
    for version in [247, 290, 481, 500, 555] {
        // Vorbis passes below 32 bytes and passes below one frame are empty.
        for (file_type, rate, end, fails) in [
            (1, 1000, 15, true),
            (1, 1000, 16, false),
            (2, 1000, 1, false),
            (2, 900, 1, true),
            (2, 1000, 0, true),
        ] {
            let mut node = wave(500);
            node.file.file_type = file_type;
            node.file.sample_rate = rate;
            node.end = end;
            node.seek(0);
            assert_eq!(
                matches!(
                    node.prefill(version),
                    Err(Fault::Invalid("sound loop has no PCM frames"))
                ),
                fails,
                "{version}/{file_type}/{rate}/{end}"
            );
        }
    }
}

#[test]
fn vorbis_seeks_by_floating_point_seconds() {
    for (start, frame) in [(43, 429), (44, 440), (141, 1409), (142, 1419)] {
        let mut node = wave(50000);
        node.file.sample_rate = 10000;
        node.file.total_ms = 5000;
        node.seek(start);
        assert_eq!(node.decoder_position, 20 * i64::from(start));
        node.file.file_type = 1;
        node.seek(start);
        assert_eq!(node.position, 20 * i64::from(start));
        assert_eq!(node.decoder_position, 2 * frame, "{start}");
    }
}

#[test]
fn a_failed_resume_forgets_the_decoded_bytes_in_555() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut node = wave(50000);
    node.file.sample_rate = 10000;
    node.file.total_ms = 5000;
    node.end = 5000;
    // The first half of 10000 bytes leaves 2288 of three reads.
    start(&mut runtime, b"voice", node);
    runtime.now = 1;
    runtime.pause(b"voice", true, &mut Silent).unwrap();
    let node = runtime.nodes.get_mut(b"voice".as_slice()).unwrap();
    node.buffer = true;
    assert_eq!(node.pcm.pending_bytes(), 2288);
    runtime.pause(b"voice", false, &mut Silent).unwrap();
    let node = runtime.nodes.get_mut(b"voice".as_slice()).unwrap();
    assert_eq!(node.pcm.pending_bytes(), 0);
    node.fill_half(555, 10000).unwrap();
    assert_eq!(node.pcm.source_at(10000), Some(Some(12288)));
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

struct Silent;

impl Host for Silent {
    fn word(&mut self, _: crate::vm::Site, _: &[u8]) -> std::io::Result<()> {
        Ok(())
    }
    fn effect(
        &mut self,
        _: &crate::ybn::Command<'_>,
        _: &crate::ybn::Script,
        _: &[crate::ybn::Argument],
    ) -> crate::vm::Effect {
        crate::vm::Effect::Ignore
    }
}

/// Start `node` under `id` as if by PLAY.
fn start(runtime: &mut Runtime, id: &[u8], mut node: Node) {
    node.position_tick = runtime.now;
    node.prefill(runtime.version).unwrap();
    runtime.insert(id).unwrap();
    runtime.nodes.insert(id.to_vec(), node);
    runtime.mark_active(id).unwrap();
}

fn advance_both(long: &mut Runtime, short: &mut Runtime, until: i64) {
    long.advance(until, &mut Silent).unwrap();
    while short.now < until {
        let next = (short.now + 20).min(until);
        short.advance(next, &mut Silent).unwrap();
    }
    assert_eq!(long.now, short.now);
    assert_eq!(long.next_worker, short.next_worker);
    assert_eq!(long.last_update, short.last_update);
    assert_eq!(long.active, short.active);
    for (id, node) in &short.nodes {
        assert!(long.nodes[id] == *node, "{:?}", String::from_utf8_lossy(id));
    }
}

#[test]
fn a_long_wait_ends_in_the_same_state_as_many_short_ones() {
    for version in [247, 290, 481, 500, 555] {
        for case in 0..8 {
            let build = || {
                let mut runtime = Runtime::new(version, true).unwrap();
                runtime.advance(7, &mut Silent).unwrap();
                let mut node = wave(137);
                match case {
                    // Only the private leaf.
                    0 => return runtime,
                    // Endless, finite and almost endless loops.
                    1 => {}
                    2 => (node.loops, node.decoder_loops) = (3000, 3000),
                    3 => (node.loops, node.decoder_loops) = (i32::MAX, i32::MAX),
                    // The count has passed the requested one, or wraps to it.
                    4 => (node.loops, node.loop_count) = (2, 3),
                    5 => node.loop_count = -2000,
                    // A fade that never moves.
                    6 => {
                        node.volume = 0;
                        node.set_fade(0, 0, 1, 5000, 2).unwrap();
                    }
                    // A fade frozen by the object's own pause.
                    _ => {
                        node.set_fade(0, 0, 256, 90_000, 2).unwrap();
                        node.paused = true;
                        node.pause_tick = 7;
                        node.buffer = false;
                    }
                }
                start(&mut runtime, b"x", node);
                runtime
            };
            let (mut long, mut short) = (build(), build());
            for until in [5_000, 400_013, 400_014] {
                advance_both(&mut long, &mut short, until);
            }
        }
    }
}

#[test]
fn a_wait_of_any_length_ends() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, true).unwrap();
        start(&mut runtime, b"x", wave(300));
        let mut finite = wave(1234);
        (finite.loops, finite.decoder_loops) = (i32::MAX, i32::MAX);
        start(&mut runtime, b"y", finite);
        let mut paused = wave(777);
        paused.set_fade(0, 0, 256, 90_000, 2).unwrap();
        paused.paused = true;
        paused.pause_tick = 0;
        start(&mut runtime, b"z", paused);
        runtime.advance(86_400_000, &mut Silent).unwrap();
        assert_eq!(runtime.nodes[b"x".as_slice()].loop_count, 288_000);
        assert!(runtime.nodes[b"y".as_slice()].loop_count > 69_000);
        runtime
            .advance(9_000_000_000_000_000_000, &mut Silent)
            .unwrap();
        assert_eq!(runtime.now, 9_000_000_000_000_000_000);
        assert!(!runtime.nodes[b"y".as_slice()].playing());
        runtime.advance(i64::MAX, &mut Silent).unwrap();
    }
}

#[test]
fn a_long_source_keeps_its_time_and_count_through_a_longer_wait() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, true).unwrap();
        let mut node = wave(5_444_411);
        node.file.channels = 2;
        node.file.sample_rate = 44100;
        node.file.total_ms = 123_456;
        node.end = 123_456;
        start(&mut runtime, b"x", node);
        // Each pass takes 6173 iterations and starts again at zero.
        for days in [1, 100, 10_000] {
            let now = days * 86_400_000 + 7;
            runtime.advance(now, &mut Silent).unwrap();
            let node = &runtime.nodes[b"x".as_slice()];
            let (passes, rest) = (now / 20 / 6173, now / 20 % 6173);
            assert_eq!(i64::from(node.loop_count), passes, "{version}/{days}");
            assert_eq!(node.time(), rest * 20, "{version}/{days}");
        }
        // The count wraps onto the requested zero.
        runtime.advance(i64::MAX, &mut Silent).unwrap();
        assert!(!runtime.nodes[b"x".as_slice()].playing());
    }
}

#[test]
fn a_host_position_is_read_on_every_update() {
    struct Positioned(usize);
    impl Host for Positioned {
        fn word(&mut self, _: crate::vm::Site, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
        fn effect(
            &mut self,
            _: &crate::ybn::Command<'_>,
            _: &crate::ybn::Script,
            _: &[crate::ybn::Argument],
        ) -> crate::vm::Effect {
            crate::vm::Effect::Ignore
        }
        fn sound_position(
            &mut self,
            _: &[u8],
        ) -> std::io::Result<Option<super::super::SoundPosition>> {
            self.0 += 1;
            Ok(Some(super::super::SoundPosition {
                time_bytes: 0,
                sample: SoundSamplePosition::Silence,
            }))
        }
    }
    let mut runtime = Runtime::new(555, true).unwrap();
    start(&mut runtime, b"x", wave(300));
    let mut host = Positioned(0);
    runtime.advance(1_000_000, &mut host).unwrap();
    assert_eq!(host.0, 50_000);
}
