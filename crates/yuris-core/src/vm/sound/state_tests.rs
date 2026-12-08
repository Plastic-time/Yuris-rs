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

/// Samples have their frame and channel as their value.
struct Samples(Option<SoundSamplePosition>, u64);

impl Host for Samples {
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
    fn sound_position(&mut self, _: &[u8]) -> std::io::Result<Option<super::super::SoundPosition>> {
        Ok(self.0.map(|sample| super::super::SoundPosition {
            time_bytes: 0,
            sample,
        }))
    }
    fn sound_sample(&mut self, _: &[u8], frame: u64, channel: u16) -> std::io::Result<Option<i16>> {
        Ok((frame < self.1).then_some(frame as i16 * 10 + channel as i16))
    }
}

#[test]
fn data_queries_at_the_edges_of_a_buffer_and_source() {
    let data = |node: &Node, host: &mut Samples| {
        let mut runtime = Runtime::new(481, false).unwrap();
        runtime.insert(b"x").unwrap();
        runtime.nodes.insert(b"x".to_vec(), node.clone());
        [b"DATALEFT".as_slice(), b"DATARIGHT"]
            .map(|field| runtime.query(b"x", field, host).unwrap())
    };
    let mut stereo = wave(500);
    stereo.file.channels = 2;
    stereo.prefill(481).unwrap();
    let mut host = Samples(None, 500);
    for (position, left, right) in [
        // The right sample is the next frame's left one.
        (0, 0, 10),
        (4, 10, 20),
        (1992, 4980, 4990),
        // The second half has not been filled yet.
        (1996, 4990, 0),
        (2000, 0, 0),
        // The next frame is beyond the buffer.
        (3996, 0, -1),
    ] {
        stereo.ring_position = position;
        assert_eq!(data(&stereo, &mut host), [left, right], "{position}");
    }
    let mut mono = wave(500);
    mono.prefill(481).unwrap();
    mono.ring_position = 998;
    assert_eq!(data(&mono, &mut host), [4990, 4990]);
    mono.buffer = false;
    assert_eq!(data(&mono, &mut host), [-1, -1]);
    for (channels, bits) in [(3, 16), (2, 24), (1, 4)] {
        let mut node = stereo.clone();
        node.file.channels = channels;
        node.file.bits_per_sample = bits;
        assert_eq!(data(&node, &mut host), [-1, -1]);
    }
    // A host gives a byte of the source. These samples have no limit.
    for (byte, left, right) in [
        (0, 0, 10),
        (6, 11, 21),
        (1996, 4990, -1),
        (2000, -1, -1),
        (u64::MAX - 1, -1, -1),
    ] {
        let mut host = Samples(Some(SoundSamplePosition::SourceByte(byte)), u64::MAX);
        assert_eq!(data(&stereo, &mut host), [left, right], "{byte}");
    }
    let mut host = Samples(Some(SoundSamplePosition::SourceByte(400)), 100);
    assert_eq!(data(&stereo, &mut host), [-1, -1]);
    host.0 = Some(SoundSamplePosition::Unavailable);
    assert_eq!(data(&stereo, &mut host), [-1, -1]);
    host.0 = Some(SoundSamplePosition::Silence);
    assert_eq!(data(&stereo, &mut host), [0, 0]);
    // The private leaf's samples are never read.
    let mut private = wave(500);
    private.private_uid = true;
    private.prepared = true;
    let mut host = Samples(None, 500);
    assert_eq!(data(&private, &mut host), [0, 0]);
    private.file.bits_per_sample = 8;
    assert_eq!(data(&private, &mut host), [0, 0]);
    private.prepared = false;
    assert_eq!(data(&private, &mut host), [0, 0]);
    private.buffer = false;
    assert_eq!(data(&private, &mut host), [-1, -1]);
}

#[test]
fn a_clock_origin_moves_every_time() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, true).unwrap();
        let mut node = wave(5000);
        node.volume = 0;
        node.set_fade(0, 0, 256, 1000, 2).unwrap();
        start(&mut runtime, b"x", node);
        runtime.clock_origin(700_000);
        assert!(runtime.has_work());
        assert_eq!(runtime.next_worker, 700_020);
        assert!(
            runtime
                .nodes
                .values()
                .all(|node| node.position_tick == 700_000)
        );
        // The pass of a waited command at the origin moves nothing.
        runtime.flush(&mut Silent).unwrap();
        assert_eq!(runtime.nodes[b"x".as_slice()].volume, 0);
        runtime.advance(700_019, &mut Silent).unwrap();
        assert_eq!(runtime.nodes[b"x".as_slice()].time(), 0);
        runtime.advance(700_020, &mut Silent).unwrap();
        let node = &runtime.nodes[b"x".as_slice()];
        assert_eq!((node.time(), node.volume), (20, 5), "{version}");
        assert!(runtime.advance(700_019, &mut Silent).is_err());
    }
}

/// The pass that a waited command waits for runs the natural ends, which
/// move TIME, however soon after the previous pass it comes. Every worker
/// pass runs them after the queue (555 `0x41c7cd..0x41c7f6`).
#[test]
fn a_waited_command_runs_a_whole_pass() {
    for version in [247, 290, 481, 500, 555] {
        for now in [1, 19, 20] {
            let mut runtime = Runtime::new(version, true).unwrap();
            start(&mut runtime, b"x", wave(5000));
            runtime.now = now;
            runtime.flush(&mut Silent).unwrap();
            assert_eq!(runtime.nodes[b"x".as_slice()].time(), now, "{version}");
            assert_eq!(runtime.next_worker, now + 20);
        }
    }
}

#[test]
fn an_idle_worker_starts_twenty_milliseconds_after_the_first_command() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        assert!(!runtime.has_work());
        runtime.advance(1000, &mut Silent).unwrap();
        assert_eq!(runtime.next_worker, 1020);
        // A queued command does not shorten the sleep.
        runtime.enqueue(b"x", Operation::Speed).unwrap();
        assert!(runtime.has_work());
        assert_eq!(runtime.next_worker, 1020, "{version}");
        runtime.advance(1019, &mut Silent).unwrap();
        assert!(runtime.has_work());
        runtime.advance(1020, &mut Silent).unwrap();
        assert!(!runtime.has_work());
        assert_eq!(runtime.next_worker, 1040);
    }
}

/// SOUNDEND queues a clear for every object that it frees (247
/// `0x427a12..0x427a24`, 555 `0x44eab4..0x44eb43`) and waits only for one
/// that plays. The worker chooses its sleep before it sleeps (481
/// `0x4225ed..0x422604`, 555 `0x41c6ed..0x41c731`), so the clear of a silent
/// object waits for the next pass at its usual time. An unknown ID queues
/// nothing.
#[test]
fn soundend_of_a_silent_object_keeps_the_sleep() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, true).unwrap();
        start(&mut runtime, b"x", wave(50_000));
        runtime.insert(b"y").unwrap();
        runtime.advance(1000, &mut Silent).unwrap();
        assert_eq!(runtime.next_worker, 1020);
        runtime.remove(b"absent", &mut Silent).unwrap();
        assert_eq!(runtime.next_worker, 1020);
        runtime.remove(b"y", &mut Silent).unwrap();
        assert_eq!(runtime.next_worker, 1020, "{version}");
    }
}

#[test]
fn soundend_of_an_unknown_id_leaves_pending_operations_for_the_worker() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, true).unwrap();
        start(&mut runtime, b"x", wave(50_000));
        runtime.insert(b"y").unwrap();
        runtime.advance(1000, &mut Silent).unwrap();
        let before = runtime.nodes[b"x".as_slice()].clone();
        runtime.enqueue(b"x", Operation::Volume(73)).unwrap();
        runtime.enqueue(b"x", Operation::Pan(-37)).unwrap();

        runtime.remove(b"absent", &mut Silent).unwrap();
        assert_eq!(
            runtime.queue.len(),
            2,
            "{version}: missing ID consumed the queue"
        );
        assert!(runtime.nodes[b"x".as_slice()] == before, "{version}");
        assert_eq!(runtime.next_worker, 1020, "{version}");

        runtime.advance(1019, &mut Silent).unwrap();
        assert_eq!(runtime.queue.len(), 2, "{version}");
        runtime.advance(1020, &mut Silent).unwrap();
        assert!(runtime.queue.is_empty(), "{version}");
        let node = &runtime.nodes[b"x".as_slice()];
        assert_eq!((node.volume, node.pan), (73, -37), "{version}");

        // An existing ID still uses the host's pre-removal barrier.
        runtime.enqueue(b"x", Operation::Volume(91)).unwrap();
        runtime.remove(b"y", &mut Silent).unwrap();
        assert!(runtime.queue.is_empty(), "{version}");
        assert_eq!(runtime.nodes[b"x".as_slice()].volume, 91, "{version}");
        assert!(!runtime.exists(b"y"), "{version}");
    }
}

#[test]
fn the_cursor_moves_by_the_request_for_the_buffers_pitch() {
    let moved = |rate, pitch| {
        let mut node = wave(500);
        node.file.sample_rate = rate;
        node.buffer_pitch = pitch;
        node.advance_cursor(1000, 555)
            .map(|()| node.frame_fraction + 1000 * (node.ring_position / node.block_align()))
    };
    for (rate, pitch, frames) in [
        (1000, 0, 500),
        (1000, 256, 0),
        (1001, 512, 500),
        (1000, -1, 0),
        (1000, 513, 0),
        (1, 256, 0),
        (44100, 257, 86),
        (44100, 513, 0),
    ] {
        // The ring holds one second.
        assert_eq!(moved(rate, pitch).unwrap(), frames * 1000, "{rate}/{pitch}");
    }
    assert!(matches!(
        moved(0, 256),
        Err(Fault::Invalid("sound playback frequency"))
    ));
    // Fractions of a frame add up, and one byte counts.
    let mut node = wave(500);
    node.file.bits_per_sample = 8;
    node.file.sample_rate = 30;
    let mut positions = Vec::new();
    for tick in 1..6 {
        node.advance_cursor(tick * 20, 555).unwrap();
        node.count_position(b"x", 555, &mut Silent).unwrap();
        positions.push(node.position);
    }
    assert_eq!(positions, [0, 1, 1, 2, 3]);
    // A seek drops the fraction.
    node.advance_cursor(101, 555).unwrap();
    assert_ne!(node.frame_fraction, 0);
    node.seek(0);
    assert_eq!(node.frame_fraction, 0);
}

#[test]
fn single_bytes_of_silence_and_source_are_read() {
    let mut node = wave(4097);
    node.file.bits_per_sample = 8;
    // The first byte is padding, the last read has one byte, and the pass
    // starts again.
    node.seek(-1);
    let mut bytes = Vec::new();
    for _ in 0..5 {
        node.fill_half(247, 0).unwrap();
        bytes.extend((0..1000).map(|byte| node.pcm.source_at(byte).unwrap()));
    }
    assert_eq!(bytes[0], None);
    for (byte, source) in bytes[1..].iter().enumerate() {
        assert_eq!(*source, Some(byte as i64 % 4097));
    }
}

#[test]
fn a_refill_waits_until_the_cursor_is_inside_the_other_half() {
    for (position, half, refilled) in [
        (0, 1, true),
        (498, 1, true),
        (500, 1, false),
        (502, 1, false),
        (0, 2, false),
        (498, 2, false),
        (500, 2, false),
        (502, 2, true),
    ] {
        let mut node = wave(500);
        node.file.sample_rate = 500;
        node.seek(0);
        node.ring_position = position;
        node.refill_half = half;
        node.refill(555).unwrap();
        let filled = [0, 500].map(|byte| node.pcm.source_at(byte).is_some());
        let expected = match (refilled, half) {
            (false, _) => [false, false],
            (true, 1) => [false, true],
            _ => [true, false],
        };
        assert_eq!(filled, expected, "{position}/{half}");
        assert_eq!(node.refill_half == half, !refilled);
    }
}

#[test]
fn a_decoded_seam_holds_for_one_pass() {
    for version in [481, 555] {
        let mut node = wave(1000);
        node.file.sample_rate = 1000;
        node.seam = Some((100, 30));
        node.end = 300;
        node.ring_position = 198;
        assert!(!node.natural_end(b"x", version, &mut Silent).unwrap());
        assert_eq!((node.time(), node.loop_count), (99, 0));
        node.ring_position = 200;
        node.natural_end(b"x", version, &mut Silent).unwrap();
        assert_eq!((node.time(), node.loop_count), (30, 1));
        // The next pass ends at END again.
        node.ring_position = 400;
        node.natural_end(b"x", version, &mut Silent).unwrap();
        assert_eq!((node.time(), node.loop_count), (130, 1));
    }
}

#[test]
fn a_natural_end_clears_the_time_exactly() {
    for version in [247, 290, 481, 500, 555] {
        let mut node = wave(1000);
        node.file.bits_per_sample = 8;
        node.loops = 1;
        node.position = 1000;
        node.start = 7;
        node.restart = 9;
        node.natural_end(b"x", version, &mut Silent).unwrap();
        assert_eq!((node.state, node.time()), (0, 0));
        assert_eq!((node.start, node.restart), (0, 0));
        assert!(!node.buffer);
    }
}

#[test]
fn a_falling_fade_completes_on_its_target() {
    let mut node = Node::new();
    node.set_fade(0, 256, 0, 1024, 2).unwrap();
    node.fade(1023, 555);
    assert_eq!((node.volume, node.state), (1, 2));
    node.fade(1024, 555);
    assert_eq!((node.volume, node.state), (0, 3));
    let mut rising = Node::new();
    rising.volume = 0;
    rising.set_fade(0, 0, 256, 1024, 2).unwrap();
    rising.fade(1023, 555);
    assert_eq!((rising.volume, rising.state), (255, 2));
    rising.fade(1024, 555);
    assert_eq!((rising.volume, rising.state), (256, 3));
}

#[test]
fn fades_start_from_the_reference_until_the_first_one_ends() {
    for version in [247, 290, 481, 500, 555] {
        for (state, volume, base) in [(2, 10, 77), (3, 10, 10)] {
            let runtime = |operations: &[Operation]| {
                let mut runtime = Runtime::new(version, false).unwrap();
                let mut node = wave(500);
                node.state = state;
                runtime.insert(b"x").unwrap();
                runtime.nodes.insert(b"x".to_vec(), node);
                for &operation in operations {
                    runtime.apply(b"x", operation, &mut Silent).unwrap();
                }
                let node = &runtime.nodes[b"x".as_slice()];
                (node.state, node.target, node.reference, node.slope)
            };
            let mut node = wave(500);
            node.state = state;
            // A volume sets the target and the reference too.
            let set = Operation::Volume(77);
            assert_eq!(
                runtime(&[set, Operation::Play(1000)]),
                (2, 77, 77, 0),
                "{version}/{state}"
            );
            assert_eq!(
                runtime(&[set, Operation::Stop(1000)]),
                (4, 0, 77, -78),
                "{version}/{state}"
            );
            // A target keeps the old one as the reference.
            assert_eq!(
                runtime(&[set, Operation::Target(200), Operation::Play(1000)]),
                (2, 200, 77, 125),
                "{version}/{state}"
            );
            let mut runtime = Runtime::new(version, false).unwrap();
            node.volume = volume;
            node.reference = 77;
            node.target = 77;
            runtime.insert(b"x").unwrap();
            runtime.nodes.insert(b"x".to_vec(), node);
            for (operation, target) in [(Operation::Play(1000), 77), (Operation::Stop(1000), 0)] {
                let before = runtime.nodes.clone();
                runtime.apply(b"x", operation, &mut Silent).unwrap();
                let slope = runtime.nodes[b"x".as_slice()].slope;
                assert_eq!(slope, (target - base) * 1024 / 1000, "{version}/{state}");
                runtime.nodes = before;
            }
        }
    }
}

#[test]
fn start_and_end_are_limited_by_the_total_time() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        runtime.insert(b"x").unwrap();
        runtime.nodes.insert(b"x".to_vec(), wave(500));
        for (value, start, end) in [
            (-1, -1, -1),
            (499, 499, 499),
            (500, if version >= 481 { 0 } else { 500 }, 500),
            (501, if version >= 481 { 0 } else { 501 }, 500),
        ] {
            for operation in [
                Operation::Start(value),
                Operation::Restart(value),
                Operation::End(value),
            ] {
                runtime.apply(b"x", operation, &mut Silent).unwrap();
            }
            let node = &runtime.nodes[b"x".as_slice()];
            assert_eq!(
                (node.start, node.restart, node.end),
                (start, start, end),
                "{version}/{value}"
            );
        }
    }
}

#[test]
fn a_resume_exactly_at_end_starts_again_only_from_481() {
    for version in [290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        runtime.insert(b"x").unwrap();
        let mut node = wave(500);
        node.position = 1000;
        node.buffer = false;
        node.pause_tick = 1;
        runtime.nodes.insert(b"x".to_vec(), node);
        runtime.pause(b"x", false, &mut Silent).unwrap();
        let node = &runtime.nodes[b"x".as_slice()];
        assert_eq!(node.start, if version >= 481 { 0 } else { 500 });
        assert_eq!(node.time(), if version >= 481 { 0 } else { 490 });
        assert_eq!(node.pause_tick, 0);
    }
}

#[test]
fn a_recreated_object_takes_the_place_of_a_new_one() {
    for version in [290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, true).unwrap();
        for id in [b"x", b"y"] {
            runtime.insert(id).unwrap();
        }
        assert_eq!(runtime.rank(b"x") < runtime.rank(b"y"), version != 290);
        runtime.remove(b"x", &mut Silent).unwrap();
        assert!(!runtime.exists(b"x"));
        runtime.insert(b"x").unwrap();
        assert_eq!(runtime.rank(b"x") > runtime.rank(b"y"), version != 290);
        assert!(runtime.exists(b"S0/"));
    }
    assert!(!Runtime::new(247, true).unwrap().exists(b"S0/"));
}

#[test]
fn a_seam_is_kept_for_every_end_but_zero() {
    for (version, end, seam) in [
        (247, 400, None),
        (290, 400, None),
        (500, 400, None),
        (481, 400, Some((400, -300))),
        (481, 1, Some((1, -300))),
        (481, 0, None),
        (555, 400, Some((400, -300))),
        (555, 1, Some((1, -300))),
        (555, 0, None),
    ] {
        let mut node = wave(900);
        node.end = end;
        node.restart = -300;
        node.fill_half(version, 0).unwrap();
        // Two-second rings need no second pass for 400 ms and 300 ms of silence.
        assert_eq!(node.seam, seam, "{version}/{end}");
    }
}

#[test]
fn the_private_leaf_stays_prepared_until_its_buffer_ends() {
    for (version, root) in [(481, b"ROOT"), (555, b"ROOT")] {
        let mut runtime = Runtime::new(version, true).unwrap();
        let root = root.as_slice();
        let data = |runtime: &mut Runtime| runtime.query(root, b"DATALEFT", &mut Silent).unwrap();
        assert_eq!(data(&mut runtime), 0);
        runtime.pause(root, true, &mut Silent).unwrap();
        assert_eq!(data(&mut runtime), -1);
        runtime.advance(1, &mut Silent).unwrap();
        runtime.nodes.get_mut(root).unwrap().pause_tick = 1;
        runtime.pause(root, false, &mut Silent).unwrap();
        assert_eq!(data(&mut runtime), 0);
        let node = runtime.nodes.get_mut(root).unwrap();
        node.state = 1;
        node.prepared = false;
        assert_eq!(data(&mut runtime), 0);
        runtime
            .apply(root, Operation::Play(0), &mut Silent)
            .unwrap();
        assert_eq!(data(&mut runtime), 0);
    }
}

#[test]
fn a_vorbis_source_ends_before_a_late_decoder_time() {
    // A failed resume forgets silence that the decoder time still counts.
    for (file_type, source) in [(1, [Some(998), None]), (2, [Some(998), Some(1000)])] {
        let mut node = wave(500);
        node.file.file_type = file_type;
        node.loops = 1;
        node.decoder_loops = 1;
        node.seek(0);
        node.decoder_time = -700;
        node.prefill(247).unwrap();
        node.fill_half(247, 2000).unwrap();
        let at = |byte| node.pcm.source_at(byte).unwrap();
        assert_eq!([at(998), at(1000)], source, "{file_type}");
        assert_eq!(at(3999), None);
    }
}

#[test]
fn a_failed_resume_moves_nothing_but_the_counters() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut node = wave(5000);
    node.pause_tick = 1;
    node.position = 900;
    node.ring_position = 700;
    node.counted_position = 600;
    node.silence_bytes = 80;
    node.refill_half = 2;
    runtime.insert(b"x").unwrap();
    runtime.nodes.insert(b"x".to_vec(), node);
    runtime.pause(b"x", false, &mut Silent).unwrap();
    let node = &runtime.nodes[b"x".as_slice()];
    assert_eq!((node.position, node.start), (0, 450));
    assert_eq!((node.ring_position, node.counted_position), (700, 0));
    assert_eq!((node.silence_bytes, node.refill_half), (0, 1));
    assert_eq!((node.pause_tick, node.end), (1, 5000));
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

#[test]
fn global_pause_freezes_virtual_fades_and_time_then_resumes_without_own_pause() {
    for version in [290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut node = wave(2000);
        node.pitch = 256;
        node.volume = 0;
        node.set_fade(0, 0, 173, 1000, 2).unwrap();
        start(&mut runtime, b"voice", node);
        runtime.window_state(true, true, false);
        runtime.advance(200, &mut Silent).unwrap();
        assert_eq!(runtime.nodes[b"voice".as_slice()].volume, 34);
        runtime.window_state(false, false, false);
        runtime.advance(220, &mut Silent).unwrap();
        // Global pause runs before the 220 ms fade. The last gain was 34 at 200 ms.
        assert_eq!(
            (
                runtime.nodes[b"voice".as_slice()].time(),
                runtime.nodes[b"voice".as_slice()].volume
            ),
            (220, 34)
        );
        runtime.advance(12240, &mut Silent).unwrap();
        let node = &runtime.nodes[b"voice".as_slice()];
        assert_eq!(
            (node.time(), node.volume, node.paused),
            (220, 34, false),
            "{version}"
        );
        runtime.window_state(false, true, false);
        runtime.advance(12260, &mut Silent).unwrap();
        let resumed = runtime.nodes[b"voice".as_slice()].time();
        runtime.advance(12460, &mut Silent).unwrap();
        let node = &runtime.nodes[b"voice".as_slice()];
        assert_eq!(
            node.time(),
            resumed + 200,
            "{version}: resumed at {resumed}"
        );
        assert!(node.volume > 38);
    }
}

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
fn a_long_wait_without_sounds_ends_like_short_ones() {
    for (version, frames) in [(247, 0), (555, 0), (290, 10_500), (555, 10_500)] {
        let mut long = Runtime::new(version, false).unwrap();
        let mut short = Runtime::new(version, false).unwrap();
        for runtime in [&mut long, &mut short] {
            if frames == 0 {
                // A command for no object starts the worker once.
                runtime.enqueue(b"x", Operation::Speed).unwrap();
            } else {
                // The sound ends in the middle of the wait.
                let mut node = wave(frames);
                node.loops = 1;
                node.decoder_loops = 1;
                start(runtime, b"x", node);
            }
        }
        advance_both(&mut long, &mut short, 25_228);
        assert!(long.active.is_empty(), "{version} {frames}");
    }
}

#[test]
fn long_waits_of_many_sounds_end_like_short_ones() {
    let mut seed = 1_u32;
    let mut next = |limit: i32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 1) as i32 % limit
    };
    for case in 0..300 {
        let version = [247, 290, 481, 500, 555][case % 5];
        let mut long = Runtime::new(version, true).unwrap();
        let mut short = Runtime::new(version, true).unwrap();
        for id in [b"x", b"y"] {
            let mut node = wave(100 + next(1500) as u64);
            node.file.file_type = 1 + next(2) as i8;
            node.file.sample_rate = [900, 1000, 1000, 2000][next(4) as usize];
            node.file.total_ms = node.file.frames as i64 * 1000 / i64::from(node.file.sample_rate);
            node.end = node.file.total_ms as i32;
            if next(2) == 0 {
                node.end -= next(node.end / 2);
            }
            if next(2) == 0 {
                node.restart = next(node.end / 2);
            }
            node.loops = [0, 0, next(60), next(300), i32::MAX, -1][next(6) as usize];
            node.decoder_loops = [node.loops, 0, next(60), next(300), -5][next(5) as usize];
            node.loop_count = [0, node.loops.wrapping_sub(1 + next(90))][next(2) as usize];
            if next(2) == 0 {
                node.buffer_pitch = next(513);
            }
            node.seek([0, 0, next(node.end), -next(3000)][next(4) as usize]);
            match next(8) {
                0 => node.set_fade(0, 0, next(257), next(50_000), 2).unwrap(),
                1 => node.set_fade(0, 256, next(257), next(50_000), 4).unwrap(),
                2 => {
                    node.volume = 0;
                    let target = next(3) - 1;
                    node.set_fade(0, 0, target, 5000, 2).unwrap();
                }
                _ => {}
            }
            if version != 247 && next(6) == 0 {
                node.paused = true;
                node.pause_tick = next(5) as u32;
                node.buffer = next(3) != 0;
            }
            start(&mut long, id, node.clone());
            start(&mut short, id, node);
        }
        let mut now = 0;
        for _ in 0..3 {
            now += i64::from(9_900 + next(if case % 16 == 0 { 400_000 } else { 9_000 }));
            advance_both(&mut long, &mut short, now);
        }
    }
}

#[test]
fn long_waits_stop_before_the_last_decoded_pass() {
    for version in [247, 290, 481, 500, 555] {
        for passes in 0..70 {
            let build = || {
                let mut runtime = Runtime::new(version, true).unwrap();
                let mut node = wave(20 + 4 * (passes as u64 % 3));
                node.decoder_loops = passes;
                start(&mut runtime, b"x", node);
                runtime
            };
            let (mut long, mut short) = (build(), build());
            advance_both(&mut long, &mut short, 40_000);
        }
    }
}

#[test]
fn long_waits_keep_slow_fades() {
    for version in [247, 290, 481, 500, 555] {
        for (state, from, to, fade) in [
            (2, 0, 1, 1000),
            (2, 0, 2, 2000),
            (2, 5, 6, 1000),
            (2, 0, 1, 2000),
            (4, 1, 0, 1000),
            (4, 2, 0, 2000),
            (2, 7, 7, 1000),
        ] {
            for paused in [false, true] {
                let build = || {
                    let mut runtime = Runtime::new(version, true).unwrap();
                    let mut node = wave(1000);
                    node.volume = from;
                    node.set_fade(0, from, to, fade, state).unwrap();
                    node.paused = paused;
                    node.pause_tick = 0;
                    start(&mut runtime, b"x", node);
                    runtime
                };
                let (mut long, mut short) = (build(), build());
                advance_both(&mut long, &mut short, 30_000);
                if !paused && fade == 1000 {
                    let node = &long.nodes[b"x".as_slice()];
                    assert_eq!(node.state, if state == 2 { 3 } else { 0 });
                }
            }
        }
    }
}

#[test]
fn a_long_wait_reaches_the_siblings_of_a_released_sound_that_ends() {
    for version in [290, 481, 500, 555] {
        for fade in [12_000, 25_000, 200_000] {
            let build = || {
                let mut runtime = Runtime::new(version, true).unwrap();
                for id in [b"w", b"x", b"y"] {
                    start(&mut runtime, id, wave(300));
                }
                let node = runtime.nodes.get_mut(b"x".as_slice()).unwrap();
                node.set_fade(0, 256, 0, fade, 4).unwrap();
                node.buffer = false;
                runtime
            };
            let (mut long, mut short) = (build(), build());
            advance_both(&mut long, &mut short, 11_000);
            advance_both(&mut long, &mut short, 60_000);
        }
    }
}

#[test]
fn a_long_period_keeps_fractions_of_frames() {
    for version in [247, 481] {
        let mut runtimes = [0, 1].map(|_| {
            let mut runtime = Runtime::new(version, true).unwrap();
            for (id, rate, pitch) in [(b"x", 1001, 300), (b"y", 1009, 257)] {
                let mut node = wave(777);
                node.file.sample_rate = rate;
                node.file.total_ms = 777 * 1000 / i64::from(rate);
                node.end = node.file.total_ms as i32;
                node.buffer_pitch = pitch;
                start(&mut runtime, id, node);
            }
            runtime
        });
        let end = 1_300_000;
        runtimes[0].advance(end, &mut Silent).unwrap();
        for now in (1..=end / 20).map(|tick| tick * 20) {
            runtimes[1].advance(now, &mut Silent).unwrap();
        }
        for id in [b"x".as_slice(), b"y"] {
            let [long, short] = [0, 1].map(|index: usize| {
                let node = &runtimes[index].nodes[id];
                let time = (node.position, node.ring_position, node.frame_fraction);
                (time, node.loop_count)
            });
            assert_eq!(long, short, "{version}");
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
        // A fade that never moves, and pauses in other states.
        let mut endless = wave(300);
        endless.volume = 0;
        endless.set_fade(0, 0, 1, 5000, 2).unwrap();
        start(&mut runtime, b"v", endless);
        for (id, state) in [(b"t", 3), (b"u", 4)] {
            let mut paused = wave(300);
            paused.set_fade(0, 256, 0, 90_000, state).unwrap();
            paused.paused = true;
            start(&mut runtime, id, paused);
        }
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
