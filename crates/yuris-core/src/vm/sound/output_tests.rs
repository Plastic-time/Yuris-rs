use std::collections::HashMap;
use std::io;

use super::*;
use crate::vm::sound::state::Runtime;
use crate::vm::sound::{Decoded, SoundAsset};
use crate::vm::{Bytes, Effect, Host, Site};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Create(u64, bool),
    Volume(i32),
    Pan(i32),
    Frequency(u32),
    Play(u32, u32, u32),
    Stop,
    Release,
    Lock(u64, u64, u32),
    Write(u64, Option<u64>, u64),
    Unlock(u64, u64),
    Position(bool, bool),
}

#[derive(Default)]
struct Trace {
    calls: Vec<(Vec<u8>, Call)>,
    ticks: Vec<i64>,
    intervals: Vec<(i64, i64)>,
    cursors: HashMap<Vec<u8>, SoundCursor>,
    samples: Vec<(u64, u16)>,
    reads: Vec<(Vec<u8>, u64, u64)>,
    fail_read: Option<usize>,
    read_io_error: bool,
    disabled: bool,
    reject_interval: bool,
    disposed: Vec<Vec<u8>>,
    no_cursor: bool,
    cursor_queries: Vec<Vec<u8>>,
}

impl Trace {
    fn calls(&self, id: &[u8]) -> Vec<Call> {
        self.calls
            .iter()
            .filter(|(name, _)| name == id)
            .map(|(_, call)| call.clone())
            .collect()
    }
}

impl Host for Trace {
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    fn effect(
        &mut self,
        _: &crate::ybn::Command<'_>,
        _: &crate::ybn::Script,
        _: &[crate::ybn::Argument],
    ) -> Effect {
        Effect::Ignore
    }
    fn sound_output_enabled(&self) -> bool {
        !self.disabled
    }
    fn sound_output(&mut self, event: SoundOutput<'_>) -> io::Result<()> {
        match event {
            SoundOutput::Advance { audio_ms } => self.ticks.push(audio_ms),
            SoundOutput::Interval { audio_ms, game_ms } => {
                if self.reject_interval {
                    return Err(io::Error::other("output interval limit"));
                }
                self.intervals.push((audio_ms, game_ms));
            }
            SoundOutput::Buffer { id, operation } => {
                let call = match operation {
                    SoundBuffer::Create {
                        bytes,
                        private_wave,
                        ..
                    } => Call::Create(bytes, private_wave),
                    SoundBuffer::Volume(db) => Call::Volume(db),
                    SoundBuffer::Pan(db) => Call::Pan(db),
                    SoundBuffer::Frequency(hz) => Call::Frequency(hz),
                    SoundBuffer::Play {
                        reserved,
                        priority,
                        flags,
                    } => Call::Play(reserved, priority, flags),
                    SoundBuffer::Stop => Call::Stop,
                    SoundBuffer::Release => Call::Release,
                    SoundBuffer::Lock {
                        offset,
                        bytes,
                        flags,
                    } => Call::Lock(offset, bytes, flags),
                    SoundBuffer::Write {
                        offset,
                        source,
                        bytes,
                    } => Call::Write(offset, source, bytes),
                    SoundBuffer::Unlock {
                        first_bytes,
                        second_bytes,
                    } => Call::Unlock(first_bytes, second_bytes),
                    SoundBuffer::GetCurrentPosition { play, write } => Call::Position(play, write),
                };
                self.calls.push((id.to_vec(), call));
            }
        }
        Ok(())
    }
    fn sound_cursor(&mut self, id: &[u8]) -> io::Result<Option<SoundCursor>> {
        self.cursor_queries.push(id.to_vec());
        if self.no_cursor {
            return Ok(None);
        }
        Ok(Some(self.cursors.get(id).copied().unwrap_or(SoundCursor {
            bytes: 0,
            fraction: 0,
        })))
    }
    fn sound_output_read(&mut self, name: &[u8], source: u64, bytes: u64) -> io::Result<bool> {
        self.reads.push((name.to_vec(), source, bytes));
        if self.read_io_error {
            return Err(io::Error::other("source I/O"));
        }
        Ok(self.fail_read != Some(self.reads.len()))
    }
    fn sound_output_dispose(&mut self, id: &[u8]) -> io::Result<()> {
        self.disposed.push(id.to_vec());
        Ok(())
    }
    fn sound_asset(&mut self, name: &[u8]) -> io::Result<SoundAsset> {
        Ok(SoundAsset::Loaded(SoundFile {
            name: name.to_vec(),
            file_type: 2,
            codec: 0,
            channels: 2,
            bits_per_sample: 16,
            sample_rate: 1000,
            frames: 4000,
            total_ms: 4000,
        }))
    }
    fn sound_sample(&mut self, _: &[u8], frame: u64, channel: u16) -> io::Result<Option<i16>> {
        self.samples.push((frame, channel));
        Ok(Some(17))
    }
}

fn command(
    runtime: &mut Runtime,
    trace: &mut Trace,
    id: &[u8],
    file: bool,
    values: &[(&[u8], i64)],
) {
    request(runtime, trace, id, file, values).unwrap();
}

fn request(
    runtime: &mut Runtime,
    trace: &mut Trace,
    id: &[u8],
    file: bool,
    values: &[(&[u8], i64)],
) -> Result<(), crate::vm::Fault> {
    runtime.command(
        id,
        &Decoded {
            id: None,
            file: file.then_some(Bytes::Borrowed(b"tone")),
            numbers: values.to_vec(),
            output: None,
        },
        trace,
    )
}

#[test]
fn old_versions_visit_the_newest_object_first() {
    for (version, order) in [
        (247, [b"b", b"a"]),
        (290, [b"b", b"a"]),
        (481, [b"a", b"b"]),
        (500, [b"a", b"b"]),
        (555, [b"a", b"b"]),
    ] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        for id in [b"a", b"b"] {
            command(&mut runtime, &mut trace, id, true, &[(b"PLAY", 1)]);
        }
        trace.calls.clear();
        runtime.advance(20, &mut trace).unwrap();
        let visited = trace
            .calls
            .iter()
            .filter(|(_, call)| matches!(call, Call::Volume(_)))
            .map(|(id, _)| id.as_slice())
            .collect::<Vec<_>>();
        assert_eq!(visited, order, "{version}");
    }
}

#[test]
fn play_trace_keeps_queued_controls_before_prefill_and_initial_mute() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(
            &mut runtime,
            &mut trace,
            b"voice",
            true,
            &[
                (b"PAN", 128),
                (b"PITCH", 257),
                (b"VOLUME", 173),
                (b"PLAY", 1),
            ],
        );
        let half = if matches!(version, 481 | 555) {
            2000
        } else {
            4000
        };
        assert_eq!(
            trace.calls(b"voice"),
            [
                Call::Create(half * 2, false),
                Call::Pan(-1204),
                Call::Frequency(1001),
                Call::Lock(0, half, 0),
                Call::Write(0, Some(0), half),
                Call::Unlock(half, 0),
                Call::Volume(-10000),
                Call::Pan(-1204),
                Call::Play(0, 0, 1),
                // The rest of the pass that PLAY waits for.
                Call::Volume(-10000),
                Call::Position(true, true),
                Call::Position(true, true),
                Call::Lock(half, half, 0),
                Call::Write(half, Some(half), half),
                Call::Unlock(half, 0),
            ],
            "{version}"
        );
        // That pass stores the fade's first level.
        assert_eq!(runtime.query(b"voice", b"VOLUME", &mut trace).unwrap(), 0);
    }
}

#[test]
fn output_cursor_is_the_only_owner_of_position_and_data_reads_it_fresh() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut trace = Trace::default();
    command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
    trace.cursors.insert(
        b"voice".to_vec(),
        SoundCursor {
            bytes: 12,
            fraction: 875,
        },
    );
    runtime.advance(20, &mut trace).unwrap();
    assert_eq!(runtime.nodes[b"voice".as_slice()].ring_position, 12);
    assert_eq!(runtime.nodes[b"voice".as_slice()].frame_fraction, 875);
    assert_eq!(runtime.query(b"voice", b"TIME", &mut trace).unwrap(), 3);
    trace.cursors.insert(
        b"voice".to_vec(),
        SoundCursor {
            bytes: 20,
            fraction: 375,
        },
    );
    runtime.query(b"voice", b"DATARIGHT", &mut trace).unwrap();
    assert_eq!(trace.samples, [(6, 0)]); // Native stereo16 RIGHT reads play+4.
    assert_eq!(runtime.query(b"voice", b"TIME", &mut trace).unwrap(), 3);
    assert!(trace.calls(b"voice").ends_with(&[
        Call::Position(true, false),
        Call::Lock(20, 4, 0),
        Call::Unlock(4, 0),
    ]));
}

#[test]
fn silent_data_queries_move_the_cursor_but_not_the_time() {
    for (version, pitch) in [(481, 256), (555, 256), (555, 512)] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace {
            disabled: true,
            ..Trace::default()
        };
        command(
            &mut runtime,
            &mut trace,
            b"voice",
            true,
            &[(b"PITCH", pitch), (b"PLAY", 1)],
        );
        runtime.advance(20, &mut trace).unwrap();
        let start = runtime.query(b"voice", b"TIME", &mut trace).unwrap();
        trace.samples.clear();
        for now in [20, 30, 39] {
            runtime.advance(now, &mut trace).unwrap();
            runtime.query(b"voice", b"DATALEFT", &mut trace).unwrap();
            let time = runtime.query(b"voice", b"TIME", &mut trace).unwrap();
            assert_eq!(time, start, "{version} {now}");
        }
        let frames = |now: i64| (now * (1000 + (pitch - 256) * 500 / 256) / 1000) as u64;
        let expected: Vec<_> = [20, 30, 39].map(|now| (frames(now), 0)).into();
        assert_eq!(trace.samples, expected, "{version}");
        // The queries do not change what the worker counts.
        runtime.advance(40, &mut trace).unwrap();
        assert_eq!(
            runtime.query(b"voice", b"TIME", &mut trace).unwrap(),
            frames(40) as i64
        );
    }
}

#[test]
fn repeated_volume_requests_and_own_enable_follow_the_native_call_path() {
    let mut runtime = Runtime::new(290, false).unwrap();
    let mut trace = Trace::default();
    command(&mut runtime, &mut trace, b"g/", false, &[]);
    command(&mut runtime, &mut trace, b"g/x", true, &[]);
    command(
        &mut runtime,
        &mut trace,
        b"g/x",
        false,
        &[(b"VOLUME", 128), (b"E", 0)],
    );
    runtime.advance(20, &mut trace).unwrap();
    command(&mut runtime, &mut trace, b"g/x", false, &[(b"VOLUME", 128)]);
    runtime.advance(40, &mut trace).unwrap();
    command(&mut runtime, &mut trace, b"g/", false, &[(b"VOLUME", 256)]);
    runtime.advance(60, &mut trace).unwrap();
    let volumes: Vec<_> = trace
        .calls(b"g/x")
        .into_iter()
        .filter(|call| matches!(call, Call::Volume(_)))
        .collect();
    // E queued its captured current (256), before both explicit 128 writes.
    assert_eq!(
        volumes,
        [
            Call::Volume(0),
            Call::Volume(-1204),
            Call::Volume(-1204),
            Call::Volume(-10000)
        ]
    );
}

#[test]
fn group_fade_propagates_old_current_before_the_childs_own_fade() {
    let mut runtime = Runtime::new(290, false).unwrap();
    let mut trace = Trace::default();
    command(&mut runtime, &mut trace, b"g/", false, &[]);
    command(&mut runtime, &mut trace, b"g/", true, &[(b"PLAY", 1)]);
    command(&mut runtime, &mut trace, b"g/x", true, &[(b"PLAY", 1)]);
    runtime.advance(20, &mut trace).unwrap();
    trace.calls.clear();
    let group = runtime.nodes.get_mut(b"g/".as_slice()).unwrap();
    group.volume = 96;
    group.set_fade(20, 96, 64, 16, 2).unwrap();
    group.origin = 96;
    runtime.advance(40, &mut trace).unwrap();
    let volumes: Vec<_> = trace
        .calls(b"g/x")
        .into_iter()
        .filter(|call| matches!(call, Call::Volume(_)))
        .collect();
    assert_eq!(volumes, [Call::Volume(-1703)]);
    assert_eq!(runtime.query(b"g/", b"VOLUME", &mut trace).unwrap(), 64);
}

#[test]
fn disabled_output_keeps_the_virtual_clock_and_emits_nothing() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut trace = Trace {
        disabled: true,
        ..Trace::default()
    };
    command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
    runtime.advance(20, &mut trace).unwrap();
    assert_eq!(runtime.query(b"voice", b"TIME", &mut trace).unwrap(), 20);
    command(&mut runtime, &mut trace, b"voice", false, &[(b"PAUSE", 1)]);
    command(&mut runtime, &mut trace, b"voice", false, &[(b"PAUSE", 0)]);
    runtime.advance(60, &mut trace).unwrap();
    runtime.remove(b"voice", &mut trace).unwrap();
    assert!(trace.calls.is_empty());
    assert!(trace.ticks.is_empty());
    assert!(trace.reads.is_empty());
    assert!(trace.disposed.is_empty());
    assert!(trace.cursor_queries.is_empty());
}

fn volumes(trace: &Trace, id: &[u8]) -> Vec<Call> {
    let mut calls = trace.calls(id);
    calls.retain(|call| matches!(call, Call::Volume(_)));
    calls
}

/// Drapri's PLAY=1 polls at 0x44e55d..0x44e57f for the ACK that the consumer
/// 0x41d8a0 writes. Every pass of the worker 0x41c6e8 calls that consumer, the
/// fades 0x41d950, the natural ends 0x46abcc and the refills 0x41dc00, so the
/// pass that completes PLAY applies the new fade at once (elapsed 0: volume 0)
/// and stores current 0. A group refresh consumed later reads that 0. Here the
/// previous pass was only 5 ms earlier.
#[test]
fn a_waited_play_runs_the_fades_of_its_own_worker_pass() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut trace = Trace::default();
    command(&mut runtime, &mut trace, b"g/", false, &[]);
    runtime.advance(25, &mut trace).unwrap();
    command(&mut runtime, &mut trace, b"g/x", true, &[]);
    runtime.advance(30, &mut trace).unwrap();
    trace.calls.clear();
    command(
        &mut runtime,
        &mut trace,
        b"g/x",
        false,
        &[(b"VOLUME", 210), (b"PLAY", 1)],
    );
    let calls = trace.calls(b"g/x");
    let play = calls
        .iter()
        .position(|call| *call == Call::Play(0, 0, 1))
        .unwrap();
    // The rest of the same pass: the fade at elapsed 0, the natural-end check
    // and the refill of the second half.
    assert_eq!(
        calls[play + 1..],
        [
            Call::Volume(-10000),
            Call::Position(true, true),
            Call::Position(true, true),
            Call::Lock(2000, 2000, 0),
            Call::Write(2000, Some(2000), 2000),
            Call::Unlock(2000, 0),
        ]
    );
    assert_eq!(runtime.query(b"g/x", b"VOLUME", &mut trace).unwrap(), 0);
    command(&mut runtime, &mut trace, b"g/", false, &[(b"VOLUME", 256)]);
    runtime.advance(50, &mut trace).unwrap();
    // Mute before Play, the waited fade, the refresh of current 0 at the next
    // pass, and the fade that reaches its target 210 in the same pass.
    assert_eq!(
        volumes(&trace, b"g/x"),
        [-10000, -10000, -10000, -344].map(Call::Volume)
    );
}

#[test]
fn the_first_command_attaches_the_private_root() {
    for version in [247, 290, 481, 500, 555] {
        let mut trace = Trace::default();
        let mut runtime = Runtime::new(version, true).unwrap();
        // The command names no object and the worker has not run.
        request(&mut runtime, &mut trace, b"voice", false, &[]).unwrap();
        assert!(matches!(trace.calls[0].1, Call::Create(_, true)));
        assert_eq!(trace.ticks, [0], "{version}");
        // So does SOUNDEND, which ends the root here.
        let mut trace = Trace::default();
        let mut runtime = Runtime::new(version, true).unwrap();
        let root = trace_root(version);
        runtime.remove(root, &mut trace).unwrap();
        assert!(matches!(trace.calls[0].1, Call::Create(_, true)));
        assert!(trace.calls(root).ends_with(&[Call::Stop, Call::Release]));
        assert_eq!(trace.disposed, [root]);
    }
}

fn trace_root(version: u32) -> &'static [u8] {
    if version == 247 {
        b"YU-RIS_SYSTEM_MUTE_999999999"
    } else {
        b"ROOT"
    }
}

#[test]
fn a_fade_before_its_start_emits_the_value_two() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(
            &mut runtime,
            &mut trace,
            b"voice",
            true,
            &[(b"PLAY", 1), (b"FADE", 1000)],
        );
        runtime.advance(20, &mut trace).unwrap();
        trace.calls.clear();
        let node = runtime.nodes.get_mut(b"voice".as_slice()).unwrap();
        let before = node.volume;
        node.fade_start = 1000;
        runtime.advance(40, &mut trace).unwrap();
        assert_eq!(volumes(&trace, b"voice"), [Call::Volume(-8428)]);
        assert_eq!(runtime.nodes[b"voice".as_slice()].volume, before);
    }
}

#[test]
fn a_refill_that_cannot_be_decoded_fails_only_the_older_versions() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
        runtime.advance(20, &mut trace).unwrap();
        let half = runtime.nodes[b"voice".as_slice()].ring_bytes(version) as u64 / 2;
        trace.cursors.insert(
            b"voice".to_vec(),
            SoundCursor {
                bytes: half + 4,
                fraction: 0,
            },
        );
        trace.fail_read = Some(trace.reads.len() + 1);
        let result = runtime.advance(40, &mut trace);
        if version == 555 {
            result.unwrap();
        } else {
            assert!(matches!(
                result,
                Err(crate::vm::Fault::Invalid("sound decoding"))
            ));
        }
    }
}

#[test]
fn a_resume_replaces_the_buffer_of_a_source_loaded_during_the_pause() {
    for version in [290, 481, 500] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
        runtime.advance(20, &mut trace).unwrap();
        command(&mut runtime, &mut trace, b"voice", false, &[(b"PAUSE", 1)]);
        runtime.advance(40, &mut trace).unwrap();
        command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
        runtime.advance(60, &mut trace).unwrap();
        trace.calls.clear();
        command(&mut runtime, &mut trace, b"voice", false, &[(b"PAUSE", 0)]);
        runtime.advance(80, &mut trace).unwrap();
        let calls = trace.calls(b"voice");
        let create = calls
            .iter()
            .position(|call| matches!(call, Call::Create(..)))
            .unwrap();
        assert_eq!(
            calls[create - 2..create],
            [Call::Stop, Call::Release],
            "{version}"
        );
        assert!(calls[create..].contains(&Call::Play(0, 0, 1)));
    }
}

#[test]
fn a_long_wait_with_output_runs_every_update() {
    use crate::vm::sound::regression::Fixture;
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.wait(12_000);
        fixture.query(
            if version == 247 {
                b":YU-RIS_SYSTEM_MUTE_999999999"
            } else {
                b":ROOT"
            },
            b"VOLUME",
        );
        let mut trace = Trace::default();
        fixture.run(&mut trace).unwrap();
        let ticks: Vec<_> = (1..=600).map(|tick| tick * 20).collect();
        let mut seen = trace.ticks.clone();
        seen.dedup();
        assert_eq!(
            seen.iter()
                .filter(|&&t| t != 0)
                .copied()
                .collect::<Vec<_>>(),
            ticks
        );
        // The wait is one interval on both clocks.
        assert_eq!(trace.intervals, [(0, 0), (12_000, 12_000)], "{version}");
    }
}

#[test]
fn decibel_and_frequency_endpoints_keep_native_truncation_and_fallbacks() {
    for (volume, db) in [
        (i32::MIN, -10000),
        (-1, -10000),
        (0, -10000),
        (1, -9632),
        (2, -8428),
        (128, -1204),
        (173, -680),
        (256, 0),
        (257, 0),
        (i32::MAX, 0),
    ] {
        assert_eq!(volume_db(volume), db, "{volume}");
    }
    for (pan, db) in [
        (-1, 0),
        (0, -10000),
        (1, -9632),
        (128, -1204),
        (255, -6),
        (256, 0),
        (257, 6),
        (384, 1204),
        (511, 9632),
        (512, 10000),
        (513, 0),
    ] {
        assert_eq!(pan_db(pan), db, "{pan}");
    }
    for (pitch, hz) in [
        (-1, 44101),
        (0, 22051),
        (1, 22138),
        (256, 44101),
        (257, 44187),
        // 15*22050/256 truncates to1291; combining the divisions gives1292.
        (271, 45392),
        (511, 66064),
        (512, 66151),
        (513, 44101),
    ] {
        assert_eq!(frequency(44101, pitch), hz, "{pitch}");
    }
    assert_eq!(frequency(u32::MAX, 0), u32::MAX);
}

#[test]
fn resume_rebuilds_prefills_then_sets_target_pan_frequency_and_play() {
    for version in [290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(
            &mut runtime,
            &mut trace,
            b"voice",
            true,
            &[
                (b"PITCH", 257),
                (b"PAN", 384),
                (b"VOLUME", 173),
                (b"PLAY", 1),
            ],
        );
        trace.cursors.insert(
            b"voice".to_vec(),
            SoundCursor {
                bytes: 80,
                fraction: 0,
            },
        );
        runtime.advance(20, &mut trace).unwrap();
        trace.calls.clear();
        command(&mut runtime, &mut trace, b"voice", false, &[(b"PAUSE", 1)]);
        assert_eq!(
            trace.calls(b"voice"),
            [Call::Position(true, true), Call::Stop, Call::Release],
            "{version}"
        );
        trace.calls.clear();
        command(&mut runtime, &mut trace, b"voice", false, &[(b"PAUSE", 0)]);
        let half = if matches!(version, 481 | 555) {
            2000
        } else {
            4000
        };
        assert_eq!(
            trace.calls(b"voice"),
            [
                Call::Create(half * 2, false),
                Call::Lock(0, half, 0),
                Call::Write(0, Some(80), half),
                Call::Unlock(half, 0),
                Call::Volume(-680),
                Call::Pan(1204),
                Call::Frequency(1001),
                Call::Play(0, 0, 1),
                // The rest of the pass that PAUSE waits for.
                Call::Position(true, true),
                Call::Position(true, true),
                Call::Lock(half, half, 0),
                Call::Write(half, Some(80 + half), half),
                Call::Unlock(half, 0),
            ],
            "{version}"
        );
    }
}

#[test]
fn stopped_replay_creates_a_base_rate_buffer_without_resetting_pitch_query() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(
            &mut runtime,
            &mut trace,
            b"voice",
            true,
            &[(b"PITCH", 400), (b"PLAY", 1)],
        );
        runtime.advance(20, &mut trace).unwrap();
        command(&mut runtime, &mut trace, b"voice", false, &[(b"PLAY", 0)]);
        trace.calls.clear();
        runtime.advance(40, &mut trace).unwrap();
        assert_eq!(
            trace.calls(b"voice"),
            [
                Call::Volume(0),
                Call::Position(true, true),
                Call::Position(true, true)
            ],
            "{version}"
        );
        trace.calls.clear();
        runtime.advance(60, &mut trace).unwrap();
        assert_eq!(
            trace.calls(b"voice"),
            [Call::Volume(-10000), Call::Stop, Call::Release],
            "{version}"
        );
        trace.calls.clear();
        command(&mut runtime, &mut trace, b"voice", false, &[(b"PLAY", 1)]);
        assert!(matches!(
            trace.calls(b"voice").first(),
            Some(Call::Create(_, false))
        ));
        assert!(
            !trace
                .calls(b"voice")
                .iter()
                .any(|call| matches!(call, Call::Frequency(_)))
        );
        assert_eq!(runtime.query(b"voice", b"PITCH", &mut trace).unwrap(), 400);
    }
}

#[test]
fn recursive_removal_stops_children_before_their_group() {
    for version in [290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(&mut runtime, &mut trace, b"g/", false, &[]);
        for id in [b"g/".as_slice(), b"g/a", b"g/b"] {
            command(&mut runtime, &mut trace, id, true, &[]);
        }
        trace.calls.clear();
        runtime.remove(b"g/", &mut trace).unwrap();
        let first = if version == 290 {
            b"g/b".as_slice()
        } else {
            b"g/a"
        };
        let second = if version == 290 {
            b"g/a".as_slice()
        } else {
            b"g/b"
        };
        assert_eq!(
            trace.calls,
            vec![
                (first.to_vec(), Call::Volume(-10000)),
                (first.to_vec(), Call::Stop),
                (first.to_vec(), Call::Release),
                (second.to_vec(), Call::Volume(-10000)),
                (second.to_vec(), Call::Stop),
                (second.to_vec(), Call::Release),
                (b"g/".to_vec(), Call::Stop),
                (b"g/".to_vec(), Call::Release),
            ],
            "{version}"
        );
    }
}

#[test]
fn child_fade_overwrites_the_groups_old_gain_later_in_the_same_iteration() {
    for version in [290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(&mut runtime, &mut trace, b"g/", false, &[]);
        for id in [b"g/".as_slice(), b"g/x"] {
            command(&mut runtime, &mut trace, id, true, &[(b"PLAY", 1)]);
        }
        runtime.advance(20, &mut trace).unwrap();
        trace.calls.clear();
        for (id, current) in [(b"g/".as_slice(), 96), (b"g/x".as_slice(), 128)] {
            let node = runtime.nodes.get_mut(id).unwrap();
            node.volume = current;
            node.set_fade(20, current, 64, 16, 2).unwrap();
        }
        runtime.advance(40, &mut trace).unwrap();
        let volumes: Vec<_> = trace
            .calls(b"g/x")
            .into_iter()
            .filter(|call| matches!(call, Call::Volume(_)))
            .collect();
        assert_eq!(
            volumes,
            [Call::Volume(-2907), Call::Volume(-4816)],
            "{version}"
        );
    }
}

#[test]
fn unchanged_fades_still_emit_and_empty_groups_do_not_start_a_fade() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut trace = Trace::default();
    command(&mut runtime, &mut trace, b"g/", false, &[]);
    command(
        &mut runtime,
        &mut trace,
        b"g/x",
        true,
        &[(b"VOLUME", 1), (b"FADE", 5000), (b"PLAY", 1)],
    );
    trace.calls.clear();
    runtime.advance(40, &mut trace).unwrap();
    let volumes: Vec<_> = trace
        .calls(b"g/x")
        .into_iter()
        .filter(|call| matches!(call, Call::Volume(_)))
        .collect();
    assert_eq!(volumes, [Call::Volume(-10000), Call::Volume(-10000)]);
    command(
        &mut runtime,
        &mut trace,
        b"g/",
        false,
        &[(b"VOLUME", 64), (b"PLAY", 1)],
    );
    assert_eq!(runtime.query(b"g/", b"VOLUME", &mut trace).unwrap(), 256);
    assert_eq!(runtime.query(b"g/", b"PLAY", &mut trace).unwrap(), 0);
}

#[test]
fn initial_private_root_is_attached_before_the_first_worker_advance() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, true).unwrap();
        let mut trace = Trace::default();
        runtime.advance(20, &mut trace).unwrap();
        let id: &[u8] = if version == 247 {
            b"YU-RIS_SYSTEM_MUTE_999999999"
        } else {
            b"ROOT"
        };
        let calls = trace.calls(id);
        assert!(matches!(calls.first(), Some(Call::Create(_, true))));
        let unlock = calls
            .iter()
            .position(|call| matches!(call, Call::Unlock(_, 0)))
            .unwrap();
        assert_eq!(
            &calls[unlock + 1..unlock + 5],
            [
                Call::Volume(-10000),
                Call::Pan(0),
                Call::Play(0, 0, 1),
                Call::Volume(-8428)
            ]
        );
        assert_eq!(trace.ticks, [20, 20]);
        assert!(trace.reads.is_empty());
    }
}

#[test]
fn prefill_codec_failure_is_distinct_from_io_and_never_locks_or_starts() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace {
            fail_read: Some(1),
            ..Trace::default()
        };
        let result = request(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
        if version == 555 {
            result.unwrap();
        } else {
            assert!(matches!(
                result,
                Err(crate::vm::Fault::Invalid("sound decoding"))
            ));
        }
        let node = &runtime.nodes[b"voice".as_slice()];
        assert_eq!(node.state, 1);
        assert!(node.buffer);
        assert!(!node.prepared);
        assert!(!node.source_failed);
        assert_eq!(node.pcm.source_at(0), None);
        let bytes = if matches!(version, 481 | 555) {
            4000
        } else {
            8000
        };
        assert_eq!(trace.calls(b"voice"), [Call::Create(bytes, false)]);

        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace {
            read_io_error: true,
            ..Trace::default()
        };
        assert!(matches!(
            request(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]),
            Err(crate::vm::Fault::Host(_))
        ));
        assert_eq!(trace.calls(b"voice"), [Call::Create(bytes, false)]);
    }
}

#[test]
fn failed_555_state_zero_prefill_keeps_occupied_source_until_removal() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut trace = Trace::default();
    command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
    runtime.advance(20, &mut trace).unwrap();
    command(&mut runtime, &mut trace, b"voice", false, &[(b"PLAY", 0)]);
    runtime.advance(60, &mut trace).unwrap();
    trace.calls.clear();
    trace.fail_read = Some(trace.reads.len() + 1);
    command(&mut runtime, &mut trace, b"voice", false, &[(b"PLAY", 1)]);
    let node = &runtime.nodes[b"voice".as_slice()];
    assert_eq!(
        (node.state, node.source_failed, node.buffer, node.prepared),
        (0, true, true, false)
    );
    assert_eq!((node.start, node.time(), node.end), (0, 0, 4000));
    assert_eq!(trace.calls(b"voice"), [Call::Create(4000, false)]);
    trace.calls.clear();
    command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
    assert!(runtime.nodes[b"voice".as_slice()].source_failed);
    assert!(trace.calls(b"voice").is_empty());
    runtime.remove(b"voice", &mut trace).unwrap();
    assert_eq!(trace.disposed, [b"voice".to_vec()]);
    assert!(
        trace.calls(b"voice").is_empty(),
        "native state zero removal has no Stop/Release"
    );
    command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
    assert!(!runtime.nodes[b"voice".as_slice()].source_failed);
    assert_eq!(runtime.nodes[b"voice".as_slice()].state, 2);
}

#[test]
fn failed_555_resume_retains_pause_time_and_ends_the_recursive_visit() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut trace = Trace::default();
    command(&mut runtime, &mut trace, b"g/", false, &[]);
    for id in [b"g/a".as_slice(), b"g/b"] {
        command(&mut runtime, &mut trace, id, true, &[(b"PLAY", 1)]);
    }
    runtime.advance(20, &mut trace).unwrap();
    command(&mut runtime, &mut trace, b"g/", false, &[(b"PAUSE", 1)]);
    trace.calls.clear();
    trace.fail_read = Some(trace.reads.len() + 1);
    command(&mut runtime, &mut trace, b"g/", false, &[(b"PAUSE", 0)]);
    let first = &runtime.nodes[b"g/a".as_slice()];
    let second = &runtime.nodes[b"g/b".as_slice()];
    assert_eq!(
        (first.state, first.pause_tick, first.buffer, first.prepared),
        (3, 20, true, false)
    );
    assert_eq!(
        (second.state, second.pause_tick, second.buffer),
        (3, 20, false)
    );
    // The failed prefill, then the natural end and the refill of the same
    // pass, which the failure does not stop.
    assert_eq!(
        trace.calls(b"g/a"),
        [
            Call::Create(4000, false),
            Call::Position(true, true),
            Call::Position(true, true),
            Call::Lock(2000, 2000, 0),
            Call::Write(2000, Some(2000), 2000),
            Call::Unlock(2000, 0),
        ]
    );
    assert!(trace.calls(b"g/b").is_empty());
    assert!(!runtime.nodes[b"g/".as_slice()].paused);
    assert_eq!(runtime.query(b"g/a", b"DATALEFT", &mut trace).unwrap(), 0);
    assert!(
        trace.samples.is_empty(),
        "failed prefill must not publish a source span"
    );
}

#[test]
fn failed_555_refill_preserves_ring_and_skips_only_its_current_sibling_list() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut trace = Trace::default();
    command(&mut runtime, &mut trace, b"g/", false, &[]);
    // The pass that each PLAY waits for fills the second half.
    for id in [b"g/a".as_slice(), b"g/b", b"outside"] {
        command(&mut runtime, &mut trace, id, true, &[(b"PLAY", 1)]);
    }
    for id in [b"g/a".as_slice(), b"g/b", b"outside"] {
        trace.cursors.insert(
            id.to_vec(),
            SoundCursor {
                bytes: 2004,
                fraction: 0,
            },
        );
    }
    trace.calls.clear();
    trace.fail_read = Some(trace.reads.len() + 1);
    runtime.advance(20, &mut trace).unwrap();
    let first = &runtime.nodes[b"g/a".as_slice()];
    assert_eq!(first.refill_half, 1);
    assert_eq!(first.pcm.source_at(0), Some(Some(0)));
    assert_eq!(first.pcm.source_at(2000), Some(Some(2000)));
    assert_eq!(runtime.nodes[b"g/b".as_slice()].refill_half, 2);
    assert_eq!(runtime.nodes[b"outside".as_slice()].refill_half, 1);
    for id in [b"g/a".as_slice(), b"g/b"] {
        assert!(
            !trace
                .calls(id)
                .iter()
                .any(|call| matches!(call, Call::Lock(_, _, _)))
        );
    }
    assert!(
        trace
            .calls(b"outside")
            .iter()
            .any(|call| matches!(call, Call::Lock(0, 2000, 0)))
    );
}

#[test]
fn padding_is_written_without_source_reads_and_failed_prefixes_are_not_locked() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut trace = Trace::default();
    command(
        &mut runtime,
        &mut trace,
        b"voice",
        true,
        &[(b"START", -20), (b"PLAY", 1)],
    );
    // The prefill and the refill of the second half in the same pass.
    assert_eq!(
        trace.reads,
        [(b"tone".to_vec(), 0, 1920), (b"tone".to_vec(), 1920, 2000)]
    );
    assert!(trace.calls(b"voice").contains(&Call::Write(0, None, 80)));

    let mut runtime = Runtime::new(555, false).unwrap();
    let mut trace = Trace {
        fail_read: Some(2),
        ..Trace::default()
    };
    command(
        &mut runtime,
        &mut trace,
        b"voice",
        true,
        &[(b"END", 100), (b"PLAY", 1)],
    );
    assert_eq!(trace.reads.len(), 2);
    assert!(!trace.calls(b"voice").iter().any(|call| matches!(
        call,
        Call::Lock(_, _, _) | Call::Write(_, _, _) | Call::Play(_, _, _)
    )));
}

#[test]
fn output_intervals_are_deduplicated_and_rejected_before_long_waits_run() {
    use crate::vm::sound::regression::Fixture;
    let mut fixture = Fixture::new(555);
    fixture.wait(40);
    for _ in 0..5 {
        fixture.query(b":ROOT", b"VOLUME");
    }
    let mut trace = Trace::default();
    fixture.run(&mut trace).unwrap();
    assert_eq!(trace.intervals, [(0, 0), (40, 40)]);

    let mut fixture = Fixture::new(555);
    fixture.wait(i64::MAX / 2);
    let mut trace = Trace {
        reject_interval: true,
        ..Trace::default()
    };
    assert!(matches!(
        fixture.run(&mut trace).unwrap_err().fault,
        crate::vm::Fault::Host(_)
    ));
    assert!(trace.calls.is_empty());
}

#[test]
fn worker_cursor_checks_each_limit_before_updating_cached_position() {
    for version in [247, 290, 481, 500, 555] {
        let ring = if matches!(version, 481 | 555) {
            4000
        } else {
            8000
        };
        // Only one part is invalid in each case. DATA never runs here.
        for cursor in [
            SoundCursor {
                bytes: ring,
                fraction: 999,
            },
            SoundCursor {
                bytes: ring - 4,
                fraction: 1000,
            },
        ] {
            let mut runtime = Runtime::new(version, false).unwrap();
            let mut trace = Trace::default();
            command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
            trace.calls.clear();
            trace.cursor_queries.clear();
            trace.cursors.insert(b"voice".to_vec(), cursor);
            assert!(
                matches!(
                    runtime.advance(20, &mut trace),
                    Err(crate::vm::Fault::Invalid("sound output cursor"))
                ),
                "{version}/{cursor:?}"
            );
            assert_eq!(trace.cursor_queries, [b"voice".to_vec()]);
            assert!(trace.calls(b"voice").is_empty());
            let node = &runtime.nodes[b"voice".as_slice()];
            assert_eq!(
                (node.ring_position, node.frame_fraction, node.time()),
                (0, 0, 0)
            );
        }

        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
        trace.cursors.insert(
            b"voice".to_vec(),
            SoundCursor {
                bytes: ring - 4,
                fraction: 999,
            },
        );
        runtime.advance(20, &mut trace).unwrap();
        let node = &runtime.nodes[b"voice".as_slice()];
        assert_eq!(
            (node.ring_position, node.frame_fraction),
            (ring as i64 - 4, 999)
        );
        assert_eq!(
            node.time(),
            if version == 481 || version == 555 {
                999
            } else {
                1999
            }
        );
    }
}

#[test]
fn data_cursor_limits_are_checked_without_a_worker_or_a_play_request() {
    for version in [481, 555] {
        for cursor in [
            SoundCursor {
                bytes: 4000,
                fraction: 999,
            },
            SoundCursor {
                bytes: 3996,
                fraction: 1000,
            },
        ] {
            let mut runtime = Runtime::new(version, false).unwrap();
            let mut trace = Trace::default();
            command(&mut runtime, &mut trace, b"voice", true, &[]);
            trace.calls.clear();
            trace.cursor_queries.clear();
            trace.cursors.insert(b"voice".to_vec(), cursor);
            assert!(
                matches!(
                    runtime.query(b"voice", b"DATARIGHT", &mut trace),
                    Err(crate::vm::Fault::Invalid("sound output cursor"))
                ),
                "{version}/{cursor:?}"
            );
            assert_eq!(trace.calls(b"voice"), [Call::Position(true, false)]);
            assert_eq!(trace.cursor_queries, [b"voice".to_vec()]);
            assert!(trace.samples.is_empty());
            assert_eq!(runtime.nodes[b"voice".as_slice()].ring_position, 0);
            assert_eq!(runtime.query(b"voice", b"PLAY", &mut trace).unwrap(), 0);
        }
    }
}

#[test]
fn missing_host_cursor_keeps_time_but_data_and_paused_buffers_are_unavailable() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut trace = Trace::default();
    command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
    trace.cursors.insert(
        b"voice".to_vec(),
        SoundCursor {
            bytes: 12,
            fraction: 125,
        },
    );
    runtime.advance(20, &mut trace).unwrap();
    trace.no_cursor = true;
    runtime.advance(40, &mut trace).unwrap();
    let node = &runtime.nodes[b"voice".as_slice()];
    assert_eq!(
        (node.ring_position, node.frame_fraction, node.time()),
        (12, 125, 3)
    );
    trace.calls.clear();
    trace.cursor_queries.clear();
    assert_eq!(
        runtime.query(b"voice", b"DATALEFT", &mut trace).unwrap(),
        -1
    );
    assert_eq!(trace.calls(b"voice"), [Call::Position(true, false)]);
    assert_eq!(trace.cursor_queries, [b"voice".to_vec()]);
    assert!(trace.samples.is_empty());
    assert_eq!(runtime.query(b"voice", b"TIME", &mut trace).unwrap(), 3);

    command(&mut runtime, &mut trace, b"voice", false, &[(b"PAUSE", 1)]);
    trace.no_cursor = false;
    trace.cursors.insert(
        b"voice".to_vec(),
        SoundCursor {
            bytes: 4000,
            fraction: 1000,
        },
    );
    trace.calls.clear();
    trace.cursor_queries.clear();
    assert_eq!(
        runtime.query(b"voice", b"DATARIGHT", &mut trace).unwrap(),
        -1
    );
    runtime.advance(60, &mut trace).unwrap();
    assert!(trace.calls(b"voice").is_empty());
    assert!(
        trace.cursor_queries.is_empty(),
        "released buffers do not ask for a host cursor"
    );
    assert_eq!(runtime.query(b"voice", b"TIME", &mut trace).unwrap(), 3);
    assert_eq!(runtime.query(b"voice", b"PLAY", &mut trace).unwrap(), 1);
    assert_eq!(runtime.query(b"voice", b"PAUSE", &mut trace).unwrap(), 1);
}

#[test]
fn private_data_distinguishes_filled_pcm_ready_zero_bytes_and_no_cursor() {
    for version in [481, 555] {
        let mut runtime = Runtime::new(version, true).unwrap();
        let mut trace = Trace::default();
        runtime.advance(0, &mut trace).unwrap();
        trace.calls.clear();
        assert_eq!(runtime.query(b"ROOT", b"DATARIGHT", &mut trace).unwrap(), 0);
        assert_eq!(
            trace.calls(b"ROOT"),
            [
                Call::Position(true, false),
                Call::Lock(0, 1, 0),
                Call::Unlock(1, 0)
            ]
        );
        assert!(trace.samples.is_empty());
        assert!(
            trace.reads.is_empty(),
            "the private wave is not a host asset"
        );

        trace.no_cursor = true;
        trace.calls.clear();
        assert_eq!(runtime.query(b"ROOT", b"DATALEFT", &mut trace).unwrap(), -1);
        assert_eq!(trace.calls(b"ROOT"), [Call::Position(true, false)]);

        trace.no_cursor = false;
        command(&mut runtime, &mut trace, b"ROOT", true, &[]);
        trace.calls.clear();
        assert!(!runtime.nodes[b"ROOT".as_slice()].prepared);
        assert_eq!(runtime.query(b"ROOT", b"DATALEFT", &mut trace).unwrap(), 0);
        assert_eq!(
            trace.calls(b"ROOT"),
            [
                Call::Position(true, false),
                Call::Lock(0, 1, 0),
                Call::Unlock(1, 0)
            ]
        );
        assert_eq!(runtime.query(b"ROOT", b"PLAY", &mut trace).unwrap(), 0);
        assert!(trace.samples.is_empty());
        assert!(trace.reads.is_empty());
    }
}

#[test]
fn data_lock_split_and_right_displacement_have_separate_ring_end_guards() {
    for version in [481, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
        runtime.advance(20, &mut trace).unwrap();
        // Source bytes 0..3999 in a 4000-byte ring, with four bytes per frame.
        for (position, field, result, first, second, sample) in [
            (3998, b"DATALEFT".as_slice(), -1, 2, 2, None),
            (
                3996,
                b"DATALEFT".as_slice(),
                17,
                4,
                0,
                Some((999_u64, 0_u16)),
            ),
            (3996, b"DATARIGHT".as_slice(), -1, 4, 0, None),
            (
                3992,
                b"DATARIGHT".as_slice(),
                17,
                4,
                0,
                Some((999_u64, 0_u16)),
            ),
        ] {
            trace.calls.clear();
            trace.samples.clear();
            trace.cursors.insert(
                b"voice".to_vec(),
                SoundCursor {
                    bytes: position,
                    fraction: 999,
                },
            );
            assert_eq!(
                runtime.query(b"voice", field, &mut trace).unwrap(),
                result,
                "{version}/{position}/{field:?}"
            );
            assert_eq!(
                trace.calls(b"voice"),
                [
                    Call::Position(true, false),
                    Call::Lock(position, 4, 0),
                    Call::Unlock(first, second)
                ]
            );
            assert_eq!(trace.samples, sample.into_iter().collect::<Vec<_>>());
            assert_eq!(runtime.query(b"voice", b"TIME", &mut trace).unwrap(), 0);
        }
    }
}

#[test]
fn old_247_enable_mutes_immediate_volume_and_fade_until_enabled_again() {
    let mut runtime = Runtime::new(247, false).unwrap();
    let mut trace = Trace::default();
    command(
        &mut runtime,
        &mut trace,
        b"voice",
        true,
        &[(b"VOLUME", 128), (b"PLAY", 1)],
    );
    runtime.advance(20, &mut trace).unwrap();
    trace.calls.clear();
    command(
        &mut runtime,
        &mut trace,
        b"voice",
        false,
        &[(b"E", 0), (b"VOLUME", 173)],
    );
    runtime.advance(40, &mut trace).unwrap();
    let volumes: Vec<_> = trace
        .calls(b"voice")
        .into_iter()
        .filter(|call| matches!(call, Call::Volume(_)))
        .collect();
    assert_eq!(volumes, [Call::Volume(-10000), Call::Volume(-10000)]);
    assert_eq!(runtime.query(b"voice", b"VOLUME", &mut trace).unwrap(), 173);
    trace.calls.clear();
    command(
        &mut runtime,
        &mut trace,
        b"voice",
        false,
        &[(b"VOLUME", 128), (b"PLAY", 1)],
    );
    runtime.advance(60, &mut trace).unwrap();
    let volumes: Vec<_> = trace
        .calls(b"voice")
        .into_iter()
        .filter(|call| matches!(call, Call::Volume(_)))
        .collect();
    // The fade in the pass that PLAY waits for and its end at 60, both muted.
    assert_eq!(volumes, [Call::Volume(-10000), Call::Volume(-10000)]);
    assert_eq!(runtime.query(b"voice", b"VOLUME", &mut trace).unwrap(), 128);
    trace.calls.clear();
    command(&mut runtime, &mut trace, b"voice", false, &[(b"E", 1)]);
    runtime.advance(80, &mut trace).unwrap();
    let volumes: Vec<_> = trace
        .calls(b"voice")
        .into_iter()
        .filter(|call| matches!(call, Call::Volume(_)))
        .collect();
    assert_eq!(volumes, [Call::Volume(-1204)]);
}

#[test]
fn play_interrupts_an_unfinished_fade_out_with_versioned_retry_calls() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(
            &mut runtime,
            &mut trace,
            b"voice",
            true,
            &[
                (b"PAN", 384),
                (b"PITCH", 400),
                (b"VOLUME", 173),
                (b"PLAY", 1),
            ],
        );
        runtime.advance(20, &mut trace).unwrap();
        command(
            &mut runtime,
            &mut trace,
            b"voice",
            false,
            &[(b"PLAY", 0), (b"FADE", 100)],
        );
        runtime.advance(40, &mut trace).unwrap();
        assert_eq!(runtime.nodes[b"voice".as_slice()].state, 4);
        assert_eq!(runtime.query(b"voice", b"VOLUME", &mut trace).unwrap(), 173);
        trace.calls.clear();
        command(&mut runtime, &mut trace, b"voice", false, &[(b"PLAY", 1)]);
        let mut expected = vec![Call::Volume(-10000), Call::Stop, Call::Release];
        if version != 555 {
            let half = if version == 481 { 2000 } else { 4000 };
            expected.extend([
                Call::Create(half * 2, false),
                Call::Lock(0, half, 0),
                Call::Write(0, Some(0), half),
                Call::Unlock(half, 0),
                Call::Volume(-10000),
                Call::Pan(1204),
                Call::Play(0, 0, 1),
                // The rest of the second pass, which retries PLAY.
                Call::Volume(-10000),
                Call::Position(true, true),
                Call::Position(true, true),
                Call::Lock(half, half, 0),
                Call::Write(half, Some(half), half),
                Call::Unlock(half, 0),
            ]);
        }
        assert_eq!(trace.calls(b"voice"), expected, "{version}");
        assert_eq!(runtime.query(b"voice", b"PITCH", &mut trace).unwrap(), 400);
        assert_eq!(
            runtime.query(b"voice", b"PLAY", &mut trace).unwrap(),
            i64::from(version != 555)
        );
        assert!(trace.disposed.is_empty(), "the named object survives PLAY");
        trace.calls.clear();
        runtime.advance(60, &mut trace).unwrap();
        let volumes: Vec<_> = trace
            .calls(b"voice")
            .into_iter()
            .filter(|call| matches!(call, Call::Volume(_)))
            .collect();
        assert_eq!(
            volumes,
            // 247 and 290 retry with the target zero, which the fade of the
            // retry's own pass already reaches.
            match version {
                247 | 290 | 555 => vec![],
                481 | 500 => vec![Call::Volume(-680)],
                _ => unreachable!(),
            },
            "{version}"
        );
    }
}

/// The pass that keeps a PLAY at the head of the queue runs its fades,
/// natural ends and refills before the next pass retries it. The calls come
/// from the original handlers and worker.
#[test]
fn a_retained_play_waits_for_the_rest_of_its_pass() {
    use Call::*;
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
        command(&mut runtime, &mut trace, b"other", true, &[(b"VOLUME", 0)]);
        command(
            &mut runtime,
            &mut trace,
            b"other",
            false,
            &[(b"VOLUME", 256), (b"PLAY", 1), (b"FADE", 1000)],
        );
        runtime.advance(20, &mut trace).unwrap();
        command(
            &mut runtime,
            &mut trace,
            b"voice",
            false,
            &[(b"PLAY", 0), (b"FADE", 100)],
        );
        runtime.advance(60, &mut trace).unwrap();
        trace.calls.clear();
        command(&mut runtime, &mut trace, b"voice", false, &[(b"PLAY", 1)]);
        let voice = |call| (b"voice".to_vec(), call);
        let other = |call| (b"other".to_vec(), call);
        let mut expected = vec![
            voice(Volume(-10000)),
            voice(Stop),
            voice(Release),
            other(Volume(-4928)),
            other(Position(true, true)),
            other(Position(true, true)),
        ];
        if version != 555 {
            let half = if version == 481 { 2000 } else { 4000 };
            expected.extend([
                voice(Create(half * 2, false)),
                voice(Lock(0, half, 0)),
                voice(Write(0, Some(0), half)),
                voice(Unlock(half, 0)),
                voice(Volume(-10000)),
                voice(Pan(0)),
                voice(Play(0, 0, 1)),
            ]);
            let refill = [
                voice(Lock(half, half, 0)),
                voice(Write(half, Some(half), half)),
                voice(Unlock(half, 0)),
            ];
            if version <= 290 {
                // These workers visit the list backwards.
                expected.extend([
                    other(Volume(-4928)),
                    voice(Volume(-10000)),
                    other(Position(true, true)),
                    voice(Position(true, true)),
                    other(Position(true, true)),
                    voice(Position(true, true)),
                ]);
                expected.extend(refill);
            } else {
                expected.extend([
                    voice(Volume(-10000)),
                    other(Volume(-4928)),
                    voice(Position(true, true)),
                    other(Position(true, true)),
                    voice(Position(true, true)),
                ]);
                expected.extend(refill);
                expected.push(other(Position(true, true)));
            }
        }
        assert_eq!(trace.calls, expected, "{version}");
    }
}

#[test]
fn natural_finite_end_releases_after_position_without_an_extra_mute_or_refill() {
    for version in [247, 290, 481, 500, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(
            &mut runtime,
            &mut trace,
            b"voice",
            true,
            &[(b"END", 40), (b"LOOP", 1), (b"PLAY", 1)],
        );
        trace.cursors.insert(
            b"voice".to_vec(),
            SoundCursor {
                bytes: 80,
                fraction: 0,
            },
        );
        runtime.advance(20, &mut trace).unwrap();
        assert_eq!(runtime.query(b"voice", b"TIME", &mut trace).unwrap(), 20);
        trace.calls.clear();
        trace.cursors.insert(
            b"voice".to_vec(),
            SoundCursor {
                bytes: 160,
                fraction: 0,
            },
        );
        runtime.advance(40, &mut trace).unwrap();
        assert_eq!(
            trace.calls(b"voice"),
            [Call::Position(true, true), Call::Stop, Call::Release],
            "{version}"
        );
        assert_eq!(runtime.query(b"voice", b"PLAY", &mut trace).unwrap(), 0);
        assert_eq!(runtime.query(b"voice", b"TIME", &mut trace).unwrap(), 0);
        assert_eq!(
            runtime.query(b"voice", b"LOOPCOUNT", &mut trace).unwrap(),
            if version <= 290 { 1 } else { 0 }
        );
        assert_eq!(runtime.query(b"voice", b"EXIST", &mut trace).unwrap(), 1);
        assert!(trace.disposed.is_empty(), "natural end retains the UID");
        if matches!(version, 481 | 555) {
            trace.calls.clear();
            assert_eq!(
                runtime.query(b"voice", b"DATALEFT", &mut trace).unwrap(),
                -1
            );
            assert!(trace.calls(b"voice").is_empty());
        }
    }
}

#[test]
fn each_half_boundary_waits_for_a_strict_crossing_before_refilling() {
    for version in [247, 290, 481, 500, 555] {
        let half = if matches!(version, 481 | 555) {
            2000
        } else {
            4000
        };
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(&mut runtime, &mut trace, b"voice", true, &[(b"PLAY", 1)]);
        runtime.advance(20, &mut trace).unwrap();
        assert_eq!(runtime.nodes[b"voice".as_slice()].refill_half, 2);
        assert!(
            trace
                .calls(b"voice")
                .contains(&Call::Write(half, Some(half), half))
        );
        trace.calls.clear();
        trace.cursors.insert(
            b"voice".to_vec(),
            SoundCursor {
                bytes: half,
                fraction: 0,
            },
        );
        runtime.advance(40, &mut trace).unwrap();
        assert_eq!(
            trace.calls(b"voice"),
            [Call::Position(true, true), Call::Position(true, true)]
        );
        assert_eq!(runtime.nodes[b"voice".as_slice()].refill_half, 2);
        trace.calls.clear();
        trace.cursors.insert(
            b"voice".to_vec(),
            SoundCursor {
                bytes: half + 4,
                fraction: 0,
            },
        );
        runtime.advance(60, &mut trace).unwrap();
        assert_eq!(
            trace.calls(b"voice"),
            [
                Call::Position(true, true),
                Call::Position(true, true),
                Call::Lock(0, half, 0),
                Call::Write(0, Some(half * 2), half),
                Call::Unlock(half, 0),
            ],
            "{version}"
        );
        let node = &runtime.nodes[b"voice".as_slice()];
        assert_eq!(node.refill_half, 1);
        assert_eq!(node.pcm.source_at(0), Some(Some(half as i64 * 2)));
        assert_eq!(node.pcm.source_at(half as i64), Some(Some(half as i64)));
        trace.calls.clear();
        trace.cursors.insert(
            b"voice".to_vec(),
            SoundCursor {
                bytes: half,
                fraction: 0,
            },
        );
        runtime.advance(80, &mut trace).unwrap();
        assert_eq!(
            trace.calls(b"voice"),
            [Call::Position(true, true), Call::Position(true, true)]
        );
        assert_eq!(runtime.nodes[b"voice".as_slice()].refill_half, 1);
    }
}

#[test]
fn failed_source_group_skips_its_descendants_and_siblings_but_not_the_outer_list() {
    let mut runtime = Runtime::new(555, false).unwrap();
    let mut trace = Trace::default();
    command(&mut runtime, &mut trace, b"outer/", false, &[]);
    command(&mut runtime, &mut trace, b"outer/bad/", false, &[]);
    command(
        &mut runtime,
        &mut trace,
        b"outer/bad/",
        true,
        &[(b"PLAY", 1)],
    );
    command(&mut runtime, &mut trace, b"outer/bad/deep/", false, &[]);
    for id in [
        b"outer/bad/deep/x".as_slice(),
        b"outer/bad/y",
        b"outer/later",
        b"outside",
    ] {
        command(&mut runtime, &mut trace, id, true, &[(b"PLAY", 1)]);
    }
    // The pass that each PLAY waits for fills the second half. The timed
    // pass refills the first one.
    for id in [
        b"outer/bad/".as_slice(),
        b"outer/bad/deep/x",
        b"outer/bad/y",
        b"outer/later",
        b"outside",
    ] {
        trace.cursors.insert(
            id.to_vec(),
            SoundCursor {
                bytes: 2004,
                fraction: 0,
            },
        );
    }
    trace.calls.clear();
    trace.fail_read = Some(trace.reads.len() + 1);
    runtime.advance(20, &mut trace).unwrap();
    let failed = &runtime.nodes[b"outer/bad/".as_slice()];
    assert_eq!(
        (
            failed.state,
            failed.buffer,
            failed.prepared,
            failed.refill_half
        ),
        (3, true, true, 1)
    );
    assert_eq!(failed.pcm.source_at(0), Some(Some(0)));
    assert_eq!(failed.pcm.source_at(2000), Some(Some(2000)));
    for id in [
        b"outer/bad/deep/x".as_slice(),
        b"outer/bad/y",
        b"outer/later",
    ] {
        assert_eq!(runtime.nodes[id].refill_half, 2, "{id:?}");
        assert!(
            !trace
                .calls(id)
                .iter()
                .any(|call| matches!(call, Call::Lock(_, _, _) | Call::Write(_, _, _)))
        );
        assert_eq!(
            trace
                .calls(id)
                .iter()
                .filter(|call| matches!(call, Call::Position(_, _)))
                .count(),
            1
        );
    }
    assert!(
        !trace
            .calls(b"outer/bad/")
            .iter()
            .any(|call| matches!(call, Call::Lock(_, _, _) | Call::Write(_, _, _)))
    );
    assert_eq!(runtime.nodes[b"outside".as_slice()].refill_half, 1);
    assert!(trace.calls(b"outside").ends_with(&[
        Call::Position(true, true),
        Call::Lock(0, 2000, 0),
        Call::Write(0, Some(4000), 2000),
        Call::Unlock(2000, 0),
    ]));
    assert!(trace.disposed.is_empty());
}

#[test]
fn removing_a_large_source_tree_keeps_native_postorder_across_sort_runs() {
    for version in [290, 555] {
        let mut runtime = Runtime::new(version, false).unwrap();
        let mut trace = Trace::default();
        command(&mut runtime, &mut trace, b"g/", false, &[]);
        command(&mut runtime, &mut trace, b"g/", true, &[(b"PLAY", 1)]);
        for group in 0..10 {
            let parent = format!("g/{group:02}/");
            command(&mut runtime, &mut trace, parent.as_bytes(), false, &[]);
            command(
                &mut runtime,
                &mut trace,
                parent.as_bytes(),
                true,
                &[(b"PLAY", 1)],
            );
            for leaf in 0..6 {
                let id = format!("{parent}{leaf:02}");
                command(
                    &mut runtime,
                    &mut trace,
                    id.as_bytes(),
                    true,
                    &[(b"PLAY", 1)],
                );
            }
        }
        runtime.advance(runtime.now + 20, &mut trace).unwrap();
        trace.calls.clear();
        runtime.remove(b"g/", &mut trace).unwrap();
        let actual = trace
            .calls
            .iter()
            .filter_map(|(id, call)| matches!(call, Call::Release).then_some(id.clone()))
            .collect::<Vec<_>>();
        // Each child list is visited before its source-bearing parent. 290
        // alone visits siblings in reverse creation order, at both levels.
        let mut groups = (0..10).collect::<Vec<_>>();
        let mut leaves = (0..6).collect::<Vec<_>>();
        if version == 290 {
            groups.reverse();
            leaves.reverse();
        }
        let mut expected = Vec::new();
        for group in groups {
            let parent = format!("g/{group:02}/");
            for leaf in &leaves {
                expected.push(format!("{parent}{leaf:02}").into_bytes());
            }
            expected.push(parent.into_bytes());
        }
        expected.push(b"g/".to_vec());
        assert_eq!(actual, expected, "{version}");
        assert_eq!(trace.disposed.len(), 71);
        assert!(!runtime.exists(b"g/"));
    }
}
