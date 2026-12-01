use super::*;
use crate::vm::{Site, ymv};
use crate::ybn::{
    Command, CommandArgument, Commands, Label, Labels, Script, Variable, VariableInitial,
    VariableScope, Variables,
};
use std::{collections::HashMap, io, path::PathBuf};

const VERSIONS: [u32; 5] = [247, 290, 481, 500, 555];
type Field = (&'static [u8], Vec<u8>, u8, u8);
type Instruction = (&'static [u8], Vec<Field>);
fn int(n: i64) -> Vec<u8> {
    let mut b = b"L\x08\0".to_vec();
    b.extend(n.to_le_bytes());
    b
}
fn float(n: f64) -> Vec<u8> {
    let mut b = b"F\x08\0".to_vec();
    b.extend(n.to_le_bytes());
    b
}
fn text(s: &[u8]) -> Vec<u8> {
    let mut b = vec![b'M'];
    b.extend(((s.len() + 2) as u16).to_le_bytes());
    b.push(b'"');
    b.extend(s);
    b.push(b'"');
    b
}
fn n(name: &'static [u8], value: i64) -> Field {
    (name, int(value), 1, 0)
}
fn file() -> Field {
    (b"FILE", text(b"pac/clip.ypf"), 3, 0)
}
fn definition(name: &'static [u8], flags: u8) -> CommandArgument<'static> {
    CommandArgument {
        name,
        flags,
        type_code: u8::from(matches!(name, b"FILE" | b"CODEC")),
    }
}
fn fixture(version: u32, instructions: Vec<Instruction>, action: impl FnOnce(&Program<'_>)) {
    let volume = match version {
        247 => 9,
        290 | 500 => 11,
        _ => 12,
    };
    let mut movie = vec![
        definition(b"FILE", 0),
        definition(b"PLAY", 3),
        definition(b"X", 0),
        definition(b"Y", 0),
        definition(b"SX", 2),
        definition(b"SY", 2),
        definition(b"VOLUME", volume),
    ];
    if version <= 290 {
        movie.push(definition(b"METHOD", 3));
    }
    let mut info = [b"PLAY".as_slice(), b"X", b"Y", b"SX", b"SY", b"VOLUME"]
        .into_iter()
        .map(|name| definition(name, 3))
        .collect::<Vec<_>>();
    if matches!(version, 481 | 555) {
        info.push(definition(b"CODEC", 0));
    }
    info.push(definition(b"LET", 0));
    let commands = Commands {
        reserved: 0,
        commands: vec![
            Command {
                name: b"MOVIE",
                arguments: movie,
            },
            Command {
                name: b"MOVIEEND",
                arguments: vec![],
            },
            Command {
                name: b"MOVIEINFO",
                arguments: info,
            },
            Command {
                name: b"END",
                arguments: vec![],
            },
            Command {
                name: b"LOOPEND",
                arguments: vec![],
            },
            Command {
                name: b"WAIT",
                arguments: vec![definition(b"FRAME", 0), definition(b"TIME", 0)],
            },
            Command {
                name: b"RETURNCODE",
                arguments: vec![],
            },
        ],
        trailing: &[0; 293],
    };
    let mut code = Vec::new();
    let mut descriptors = Vec::new();
    let mut resources = Vec::new();
    let mut inline = Vec::new();
    for (line, (name, fields)) in instructions.into_iter().enumerate() {
        let opcode = commands
            .commands
            .iter()
            .position(|c| c.name == name)
            .unwrap();
        code.extend([opcode as u8, fields.len() as u8, 0, 0]);
        inline.extend([opcode as u8, fields.len() as u8]);
        inline.extend((line as u32 + 1).to_le_bytes());
        for (name, bytes, kind, assignment) in fields {
            let id = commands.commands[opcode]
                .arguments
                .iter()
                .position(|a| a.name == name)
                .unwrap();
            descriptors.extend((id as u16).to_le_bytes());
            descriptors.extend([kind, assignment]);
            descriptors.extend((bytes.len() as u32).to_le_bytes());
            descriptors.extend((resources.len() as u32).to_le_bytes());
            inline.extend((id as u16).to_le_bytes());
            inline.extend([kind, assignment]);
            inline.extend((bytes.len() as u32).to_le_bytes());
            inline.extend((resources.len() as u32).to_le_bytes());
            resources.extend(bytes);
        }
    }
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(version.to_le_bytes());
    let header = if version <= 290 {
        [
            inline.len() as u32,
            resources.len() as u32,
            32 + inline.len() as u32,
            0,
            0,
            0,
        ]
    } else {
        [
            code.len() as u32 / 4,
            code.len() as u32,
            descriptors.len() as u32,
            resources.len() as u32,
            code.len() as u32,
            0,
        ]
    };
    for v in header {
        bytes.extend(v.to_le_bytes());
    }
    if version <= 290 {
        bytes.extend(inline);
        bytes.extend(resources);
    } else {
        let count = code.len() / 4;
        bytes.extend(code);
        bytes.extend(descriptors);
        bytes.extend(resources);
        for line in 1..=count {
            bytes.extend((line as u32).to_le_bytes());
        }
    }
    let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
    let labels = Labels {
        buckets: [0; 256],
        labels: [b"SYSTEM_START".as_slice(), b"es.MoviePlay"]
            .map(|name| Label {
                name,
                checksum: 0,
                instruction: 0,
                script_id: 1,
                if_depth: 0,
                loop_depth: 0,
            })
            .into(),
    };
    let variables = Variables {
        variables: vec![Variable {
            scope: VariableScope::Global,
            extension: 0,
            script_id: 1,
            slot: 0,
            dimensions: vec![2, 8],
            initial: VariableInitial::Integer(73),
        }],
    };
    action(&Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    });
}
fn state<'a>(program: &Program<'a>, version: u32) -> State<'a> {
    let mut state = ymv::tests::state(program, version);
    state.movie = MovieRuntime::new(
        version,
        MovieConfig {
            width: 800,
            height: 600,
            method: 1,
        },
    );
    state
}
fn run<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    host: &mut Recording,
    index: usize,
) -> Result<bool, Fault> {
    let script = &program.scripts[&1];
    let instruction = &script.instructions()[index];
    execute(
        program,
        state,
        &Operands {
            script,
            id: 1,
            command: program.commands.get(instruction.opcode).unwrap(),
            args: script.arguments(instruction),
        },
        host,
    )
}
#[derive(Default)]
struct Recording {
    window_states: Vec<(u8, bool, bool)>,
    calls: Vec<&'static str>,
    missing: bool,
    fail: bool,
    codecs: usize,
    draws: bool,
    duration: Option<i64>,
    instructions: usize,
    releases: Vec<usize>,
    external_completion: bool,
    frames: Vec<i64>,
    frame_goal: usize,
    release_frames: Vec<usize>,
    diagnostics: Vec<(u32, bool)>,
    volumes: Vec<(i32, i32)>,
    released: Vec<MovieBackend>,
    /// Real time in milliseconds; a live run advances it.
    live: Option<i64>,
    open_cost: i64,
    live_frames: usize,
    release_times: Vec<i64>,
    stop_at_click: bool,
    completion_after_frames: Option<usize>,
    pending_completion: Option<MovieCompletion>,
    completion_delivered: bool,
    text_until: Option<usize>,
    text_samples: Vec<(usize, bool)>,
}
impl Host for Recording {
    fn movie_window_state(&mut self, method: u8, play: bool, active: bool) {
        self.window_states.push((method, play, active));
    }
    fn native_text_frame(&mut self, _: i64, _: bool, _: bool) -> io::Result<u8> {
        let Some(until) = self.text_until else {
            return Ok(1);
        };
        self.text_samples
            .push((self.live_frames, self.released.len() >= 2));
        Ok(u8::from(self.text_samples.len() < until))
    }
    fn movie_completed(&mut self) -> io::Result<[Option<MovieCompletion>; 2]> {
        if self
            .completion_after_frames
            .is_some_and(|after| self.live_frames >= after)
            && let Some(completion) = self.pending_completion.take()
        {
            self.completion_delivered = true;
            return Ok([Some(completion), None]);
        }
        Ok([None, None])
    }
    fn draws(&self) -> bool {
        self.draws
    }
    fn real_time(&self) -> bool {
        self.live.is_some()
    }
    fn stop_at_click(&self) -> bool {
        self.stop_at_click
    }
    fn poll_time(&mut self) -> io::Result<Option<crate::vm::Time>> {
        let now = self.live.as_mut().unwrap();
        *now += 1;
        Ok(Some(crate::vm::Time {
            elapsed_ms: *now,
            game_ms: *now,
            system_ms: *now,
        }))
    }
    fn next_frame(&mut self) -> io::Result<Option<crate::vm::InputFrame>> {
        *self.live.as_mut().unwrap() += 15;
        self.live_frames += 1;
        Ok(self.poll_time()?.map(|time| crate::vm::InputFrame {
            time,
            display_size: (800, 600),
            cursors: [(0, 0, false); 4],
            keys: [false; crate::vm::INPUT_KEYS],
            key_pressed: None,
            mouse_pressed: None,
            close_requested: false,
            maximize_requested: None,
            minimize_requested: None,
        }))
    }
    fn headless_frame(&mut self, clock: i64) -> io::Result<bool> {
        self.frames.push(clock);
        Ok(self.frames.len() == self.frame_goal)
    }
    fn instruction(&mut self, _: Site, _: &Command<'_>) -> io::Result<()> {
        self.instructions += 1;
        Ok(())
    }
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    fn movie_file(&mut self, name: &[u8]) -> io::Result<Option<MovieFile>> {
        self.calls.push("file");
        Ok((!self.missing).then(|| MovieFile {
            name: name.to_vec(),
            path: PathBuf::from("synthetic.ypf"),
        }))
    }
    fn movie_event(&mut self, _: u32, event: MovieEvent<'_>) -> io::Result<MovieReply> {
        match event {
            MovieEvent::Diagnostic { code, fatal } => self.diagnostics.push((code, fatal)),
            MovieEvent::Volume { raw, native, .. } => self.volumes.push((raw, native)),
            MovieEvent::Release { backend, .. } => {
                self.released.push(backend);
                self.release_times.extend(self.live);
                self.release_frames.push(self.frames.len());
            }
            MovieEvent::Play {
                backend,
                generation,
                ..
            } => {
                self.pending_completion = Some(MovieCompletion {
                    backend,
                    generation,
                    reason: MovieCompletionReason::Complete,
                });
                if let Some(now) = &mut self.live {
                    *now += self.open_cost;
                }
            }
            _ => {}
        }
        let name = match event {
            MovieEvent::Prepare { .. } => "prepare",
            MovieEvent::Play { .. } => "play",
            MovieEvent::Release { .. } => "release",
            MovieEvent::Stop { .. } => "stop",
            MovieEvent::Volume { .. } => "volume",
            MovieEvent::Diagnostic { fatal: true, .. } => "fatal",
            MovieEvent::Diagnostic { fatal: false, .. } => "diagnostic",
        };
        self.calls.push(name);
        if matches!(event, MovieEvent::Release { .. }) {
            self.releases.push(self.instructions);
        }
        Ok(
            if matches!(event, MovieEvent::Prepare { .. } | MovieEvent::Play { .. }) {
                if self.fail {
                    MovieReply::Failed(MovieFailure::Unsupported)
                } else if self.external_completion && matches!(event, MovieEvent::Play { .. }) {
                    MovieReply::Started
                } else {
                    MovieReply::Opened {
                        duration_ms: self.duration.unwrap_or(1000),
                    }
                }
            } else {
                MovieReply::Done
            },
        )
    }
    fn movie_codec(&mut self, _: &[u8]) -> io::Result<u8> {
        self.codecs += 1;
        Ok(2)
    }
}

#[test]
fn every_version_publishes_window_state_on_new_game_file_failure_stop_end_and_completion() {
    fn args(file: bool, numbers: Vec<(&'static [u8], i64, u8)>) -> Decoded<'static> {
        Decoded {
            file: file.then_some(Bytes::Borrowed(b"clip.mpg")),
            codec: None,
            numbers,
            output: None,
        }
    }
    for version in VERSIONS {
        fixture(version, vec![(b"END", vec![])], |program| {
            let mut h = Recording::default();
            program
                .run(&mut h, super::super::Limits::default())
                .unwrap();
            assert_eq!(h.window_states, [(1, false, false)]);
        });
        let mut h = Recording {
            external_completion: true,
            ..Default::default()
        };
        let mut movie = MovieRuntime::new(version, MovieConfig::default());
        movie.publish_window(&mut h);
        movie
            .set(&args(true, vec![(b"PLAY", 1, 0)]), &mut h, 0)
            .unwrap();
        assert_eq!(h.window_states.last(), Some(&(1, true, false)));
        movie.set(&args(true, vec![]), &mut h, 0).unwrap();
        assert_eq!(h.window_states.last(), Some(&(1, false, false)));
        movie
            .set(&args(false, vec![(b"PLAY", 1, 0)]), &mut h, 0)
            .unwrap();
        movie
            .set(&args(false, vec![(b"PLAY", 0, 0)]), &mut h, 0)
            .unwrap();
        assert_eq!(h.window_states.last(), Some(&(1, false, false)));
        movie
            .set(&args(false, vec![(b"PLAY", 1, 0)]), &mut h, 0)
            .unwrap();
        let generation = movie.generation;
        movie
            .complete(
                &mut h,
                MovieCompletion {
                    backend: MovieBackend::DirectShow,
                    generation,
                    reason: MovieCompletionReason::Complete,
                },
            )
            .unwrap();
        assert_eq!(h.window_states.last(), Some(&(1, false, false)));
        h.fail = true;
        movie
            .set(&args(false, vec![(b"PLAY", 1, 0)]), &mut h, 0)
            .unwrap();
        assert_eq!(h.window_states.last(), Some(&(1, false, false)));

        let mut movie = MovieRuntime::new(
            version,
            MovieConfig {
                method: 0,
                ..Default::default()
            },
        );
        h.fail = false;
        let method = if version == 247 {
            vec![(b"METHOD".as_slice(), 0, 0)]
        } else {
            vec![]
        };
        movie.set(&args(true, method), &mut h, 0).unwrap();
        if version == 247 {
            assert_eq!(h.window_states.last(), Some(&(0, false, true)));
        }
        movie
            .set(&args(false, vec![(b"PLAY", 1, 0)]), &mut h, 0)
            .unwrap();
        assert_eq!(h.window_states.last(), Some(&(0, true, true)));
        movie
            .set(&args(false, vec![(b"PLAY", 0, 0)]), &mut h, 0)
            .unwrap();
        assert_eq!(h.window_states.last(), Some(&(0, false, true)));
        movie
            .set(&args(false, vec![(b"PLAY", 1, 0)]), &mut h, 0)
            .unwrap();
        let generation = movie.generation;
        movie
            .complete(
                &mut h,
                MovieCompletion {
                    backend: MovieBackend::Mci,
                    generation,
                    reason: MovieCompletionReason::Complete,
                },
            )
            .unwrap();
        assert_eq!(h.window_states.last(), Some(&(0, false, true)));
        movie.end(&mut h).unwrap();
        assert_eq!(h.window_states.last(), Some(&(0, false, false)));
    }
}

#[test]
fn a_started_movie_completes_inside_a_live_task_switch() {
    for version in VERSIONS {
        fixture(
            version,
            vec![
                (b"MOVIE", vec![file(), n(b"PLAY", 1)]),
                (b"WAIT", vec![n(b"FRAME", 5)]),
                (b"END", vec![]),
            ],
            |program| {
                let mut host = Recording {
                    live: Some(0),
                    external_completion: true,
                    completion_after_frames: Some(3),
                    ..Recording::default()
                };
                program
                    .run(&mut host, crate::vm::Limits::default())
                    .unwrap();
                assert!(host.completion_delivered, "version {version}");
                assert_eq!(
                    host.released,
                    [MovieBackend::DirectShow, MovieBackend::DirectShow]
                );
                assert!(
                    host.release_times[1] >= 3 * 16 && host.release_times[1] < 5 * 16,
                    "version {version}"
                );
            },
        );
    }
}

#[test]
fn movie_eof_is_delivered_while_a_live_producer_waits_for_text_progress() {
    for version in VERSIONS {
        fixture(
            version,
            vec![(b"MOVIE", vec![file(), n(b"PLAY", 1)]), (b"END", vec![])],
            |program| {
                let mut s = state(program, version);
                s.live = Some(crate::vm::Live::new(version, program.commands.trailing).unwrap());
                let mut host = Recording {
                    live: Some(0),
                    external_completion: true,
                    completion_after_frames: Some(2),
                    text_until: Some(5),
                    ..Recording::default()
                };
                run(program, &mut s, &mut host, 0).unwrap();
                s.current.text_wait = true;
                let wake = s.frame_wait(1);
                let resumed = s
                    .switch(
                        crate::vm::Pc {
                            script: 1,
                            index: 1,
                        },
                        Some(wake),
                        &mut host,
                    )
                    .unwrap();
                assert!(resumed.is_some());
                assert!(
                    host.completion_delivered && !s.movie.play,
                    "version {version}"
                );
                assert_eq!(
                    host.text_samples,
                    [(1, false), (2, true), (3, true), (4, true), (5, true)],
                    "version {version}"
                );
                assert_eq!(
                    host.instructions, 0,
                    "the producer ran during its text wait"
                );
            },
        );
    }
}

#[test]
fn only_247_mci_resumes_the_remaining_position_after_stop_or_repeated_play() {
    for version in [247, 290] {
        fixture(
            version,
            vec![
                (b"MOVIE", vec![file(), n(b"PLAY", 1)]),
                (b"MOVIE", vec![n(b"PLAY", 0)]),
                (b"MOVIE", vec![n(b"PLAY", 1)]),
                (b"MOVIE", vec![n(b"PLAY", 1)]),
            ],
            |program| {
                let mut state = state(program, version);
                state.movie.method = 0;
                let mut host = Recording::default();
                run(program, &mut state, &mut host, 0).unwrap();
                state.clock_ms = 400;
                run(program, &mut state, &mut host, 1).unwrap();
                state.clock_ms = 5000;
                run(program, &mut state, &mut host, 2).unwrap();
                state.clock_ms = 5500;
                run(program, &mut state, &mut host, 3).unwrap();
                let end = if version == 247 { 5600 } else { 6500 };
                state.movie.advance(&mut host, end - 1).unwrap();
                assert!(state.movie.play);
                state.movie.advance(&mut host, end).unwrap();
                assert!(!state.movie.play, "version {version}");
                // Playing again after the end starts over.
                state.clock_ms = 10_000;
                run(program, &mut state, &mut host, 3).unwrap();
                state.movie.advance(&mut host, 10_999).unwrap();
                assert!(state.movie.play, "version {version}");
                state.movie.advance(&mut host, 11_000).unwrap();
                assert!(!state.movie.play, "version {version}");
            },
        );
    }
}

#[test]
fn a_failed_open_yields_one_round_and_then_resumes_the_next_instruction() {
    for version in VERSIONS {
        fixture(
            version,
            vec![
                (b"MOVIE", vec![file(), n(b"PLAY", 1)]),
                (b"MOVIE", vec![n(b"X", 7)]),
                (b"END", vec![]),
            ],
            |program| {
                let mut host = Recording {
                    fail: true,
                    ..Default::default()
                };
                assert_eq!(
                    program
                        .run(&mut host, super::super::Limits::default())
                        .unwrap(),
                    super::super::Stop::End
                );
                assert_eq!(host.instructions, 3, "version {version}");
                assert_eq!(host.calls.iter().filter(|&&call| call == "play").count(), 1);
                assert!(host.calls.contains(&"diagnostic"));
            },
        );
    }
}

#[test]
fn a_host_clock_owns_completion_until_the_matching_eof_arrives() {
    fixture(
        555,
        vec![(b"MOVIE", vec![file(), n(b"PLAY", 1)])],
        |program| {
            let mut state = state(program, 555);
            let mut host = Recording {
                external_completion: true,
                ..Default::default()
            };
            run(program, &mut state, &mut host, 0).unwrap();
            host.calls.clear();
            state.movie.advance(&mut host, i64::MAX).unwrap();
            assert!(state.movie.play);
            assert!(host.calls.is_empty());
            state
                .movie
                .complete(
                    &mut host,
                    MovieCompletion {
                        backend: MovieBackend::DirectShow,
                        generation: state.movie.generation,
                        reason: MovieCompletionReason::Complete,
                    },
                )
                .unwrap();
            assert!(!state.movie.play);
            assert_eq!(host.calls, ["release"]);
        },
    );
}

#[test]
fn only_a_task_stuck_at_one_time_moves_the_headless_clock_while_a_movie_plays() {
    for version in VERSIONS {
        for draws in [false, true] {
            let run = |polls: usize| {
                let mut instructions = vec![(b"MOVIE".as_slice(), vec![file(), n(b"PLAY", 1)])];
                instructions.extend((0..polls).map(|_| (b"MOVIEINFO".as_slice(), vec![])));
                instructions.push((b"END", vec![]));
                let mut host = Recording {
                    draws,
                    duration: Some(20),
                    ..Default::default()
                };
                fixture(version, instructions, |program| {
                    program
                        .run(&mut host, super::super::Limits::default())
                        .unwrap();
                });
                (host.releases, host.frames)
            };
            // The 290 text clock keeps its own millisecond for every 1024 instructions.
            let legacy = draws && version == 290;
            let (releases, frames) = run(8000);
            assert_eq!(releases, [1], "{version} {draws}");
            assert!(frames.is_empty(), "{version} {draws}");
            let (releases, frames) = run(70_000);
            // Two steps of 16 ms pass the 20 ms movie.
            let end = if legacy { 20 * 1024 - 1 } else { 65 * 1024 - 1 };
            assert_eq!(releases, [1, end], "{version} {draws}");
            assert!(
                frames.is_empty(),
                "a poll is not a frame: {version} {draws}"
            );
        }
    }
}

#[test]
fn a_movie_ends_on_its_frame_while_the_only_task_waits_for_text() {
    // No instruction follows the text wait.
    for version in [481, 500, 555] {
        for duration in [16, 250, 251, 1000, 1001, 5000] {
            let instructions = vec![
                (b"MOVIE".as_slice(), vec![file(), n(b"PLAY", 1)]),
                (b"RETURNCODE", vec![]),
                (b"END", vec![]),
            ];
            let mut host = Recording {
                draws: true,
                duration: Some(duration),
                frame_goal: 6,
                ..Default::default()
            };
            fixture(version, instructions, |program| {
                program
                    .run(&mut host, super::super::Limits::default())
                    .unwrap();
            });
            assert_eq!(host.frames.len(), 6, "{version} {duration}");
            // The first frame at or after the end is the next one to appear.
            let end = host.frames.iter().position(|&frame| frame >= duration);
            let end = end.into_iter().collect::<Vec<_>>();
            assert_eq!(host.release_frames[1..], end, "{version} {duration}");
        }
    }
}

#[test]
fn all_guards_run_before_coordinates_method_or_host_calls() {
    for version in VERSIONS {
        for bad in [n(b"SX", 0), n(b"SY", -1), n(b"PLAY", 2), n(b"VOLUME", 257)] {
            fixture(
                version,
                vec![(b"MOVIE", vec![n(b"X", 47), file(), bad])],
                |p| {
                    let mut s = state(p, version);
                    let mut h = Recording::default();
                    assert!(run(p, &mut s, &mut h, 0).is_err());
                    assert_eq!(s.movie.rect.x, 0);
                    assert!(h.calls.is_empty());
                },
            );
        }
    }
}

#[test]
fn file_defaults_follow_assignments_and_failure_skips_later_fields() {
    for version in VERSIONS {
        let mut sx = n(b"SX", 3);
        sx.3 = 1;
        fixture(
            version,
            vec![
                (b"MOVIE", vec![n(b"SX", 10)]),
                (b"MOVIE", vec![file(), sx, n(b"VOLUME", 7), n(b"PLAY", 1)]),
            ],
            |p| {
                let mut s = state(p, version);
                let mut h = Recording::default();
                run(p, &mut s, &mut h, 0).unwrap();
                h.missing = true;
                let result = run(p, &mut s, &mut h, 1);
                assert_eq!(s.movie.rect.width, 13);
                assert_eq!(s.movie.rect.height, 600);
                assert_eq!(s.movie.volume, 256);
                assert!(!s.movie.play);
                assert_eq!(result.is_ok(), version == 555);
                assert_eq!(
                    h.calls,
                    if version == 555 {
                        vec!["file"]
                    } else {
                        vec!["file", "fatal"]
                    }
                );
            },
        );
    }
}

#[test]
fn file_without_rectangle_fields_restores_configured_defaults_before_lookup() {
    for version in VERSIONS {
        for method in [0, 1] {
            for missing in [false, true] {
                fixture(
                    version,
                    vec![
                        (
                            b"MOVIE",
                            vec![n(b"X", 12), n(b"Y", 34), n(b"SX", 90), n(b"SY", 70)],
                        ),
                        (b"MOVIE", vec![file()]),
                    ],
                    |p| {
                        let mut s = state(p, version);
                        s.movie.method = method;
                        let mut h = Recording::default();
                        run(p, &mut s, &mut h, 0).unwrap();
                        h.missing = missing;
                        let result = run(p, &mut s, &mut h, 1);
                        assert_eq!(
                            s.movie.rect,
                            MovieRect {
                                x: 0,
                                y: 0,
                                width: 800,
                                height: 600,
                            },
                            "version={version}, method={method}, missing={missing}"
                        );
                        assert_eq!(result.is_ok(), !missing || version == 555);
                    },
                );
            }
        }
    }
}

#[test]
fn failed_directshow_reopen_yields_once_without_clearing_the_previous_byte() {
    for version in VERSIONS {
        fixture(
            version,
            vec![
                (b"MOVIE", vec![file(), n(b"PLAY", 1)]),
                (b"MOVIE", vec![n(b"PLAY", 1)]),
                (b"MOVIEEND", vec![]),
            ],
            |p| {
                let mut s = state(p, version);
                let mut h = Recording::default();
                assert!(!run(p, &mut s, &mut h, 0).unwrap());
                assert!(s.movie.play);
                h.fail = true;
                assert!(run(p, &mut s, &mut h, 1).unwrap());
                assert!(s.movie.play);
                run(p, &mut s, &mut h, 2).unwrap();
                assert!(!s.movie.play);
                assert_eq!(s.movie.volume, 256);
                assert!(s.movie.filename.is_none());
            },
        );
    }
}

#[test]
fn absent_or_empty_directshow_names_fail_before_releasing_the_current_graph() {
    for version in VERSIONS {
        fixture(
            version,
            vec![
                (b"MOVIE", vec![n(b"PLAY", 1)]),
                (b"MOVIE", vec![file(), n(b"PLAY", 1)]),
                (b"MOVIE", vec![(b"FILE", text(b""), 3, 0), n(b"PLAY", 1)]),
            ],
            |p| {
                let mut s = state(p, version);
                let mut h = Recording::default();
                assert!(run(p, &mut s, &mut h, 0).unwrap());
                assert_eq!(h.calls, ["diagnostic"]);
                assert!(!s.movie.play);
                assert!(s.movie.backends[0].file.is_none());
                assert!(!run(p, &mut s, &mut h, 1).unwrap());
                assert!(s.movie.play);
                let old_file = s.movie.backends[0].file.clone();
                let old_generation = s.movie.backends[0].generation;
                let old_end = s.movie.backends[0].end;
                h.calls.clear();
                assert!(run(p, &mut s, &mut h, 2).unwrap());
                assert_eq!(h.calls, ["file", "diagnostic"]);
                assert!(!s.movie.play);
                assert!(s.movie.backends[0].running);
                assert_eq!(s.movie.backends[0].file, old_file);
                assert_eq!(s.movie.backends[0].generation, old_generation);
                assert_eq!(s.movie.backends[0].end, old_end);
            },
        );
    }
}

#[test]
fn successful_file_does_not_release_or_stop_the_previous_graph() {
    for version in VERSIONS {
        fixture(
            version,
            vec![
                (b"MOVIE", vec![file(), n(b"PLAY", 1)]),
                (b"MOVIE", vec![file()]),
                (b"MOVIE", vec![n(b"PLAY", 0)]),
            ],
            |p| {
                let mut s = state(p, version);
                let mut h = Recording::default();
                run(p, &mut s, &mut h, 0).unwrap();
                h.calls.clear();
                run(p, &mut s, &mut h, 1).unwrap();
                assert!(!s.movie.play);
                assert_eq!(h.calls, ["file"]);
                run(p, &mut s, &mut h, 2).unwrap();
                assert_eq!(h.calls, ["file", "stop"]);
            },
        );
    }
}

#[test]
fn a_failed_mci_play_sets_the_byte_and_247_does_not_replace_the_ds_filename() {
    for version in VERSIONS {
        fixture(
            version,
            vec![(b"MOVIE", vec![file()]), (b"MOVIE", vec![n(b"PLAY", 1)])],
            |p| {
                let mut s = state(p, version);
                s.movie.method = 0;
                let mut h = Recording::default();
                run(p, &mut s, &mut h, 0).unwrap();
                assert_eq!(s.movie.filename.is_some(), version != 247);
                h.fail = true;
                assert!(!run(p, &mut s, &mut h, 1).unwrap());
                assert!(s.movie.play);
            },
        );
    }
}

#[test]
fn high_words_invalid_floats_and_assignment_results_keep_native_rules() {
    for version in VERSIONS {
        let mut fields = vec![
            n(b"PLAY", 0x1_0000_0001),
            n(b"VOLUME", 0x1_0000_0001),
            n(b"X", i64::MAX),
            n(b"SX", 1),
        ];
        if version <= 290 {
            fields.push(n(b"METHOD", 0x1_0000_0000));
        }
        fixture(
            version,
            vec![
                (b"MOVIE", fields),
                (
                    b"MOVIE",
                    vec![
                        (b"SX", int(2), 1, 2),
                        (b"VOLUME", float(f64::NAN), 2, 0),
                        (b"PLAY", float(f64::INFINITY), 2, 0),
                    ],
                ),
            ],
            |p| {
                let mut s = state(p, version);
                let mut h = Recording::default();
                run(p, &mut s, &mut h, 0).unwrap();
                assert!(!s.movie.play);
                assert_eq!(s.movie.volume, 1);
                assert_eq!(s.movie.rect.x, -1);
                assert_eq!(s.movie.method, if version == 247 { 0 } else { 1 });
                run(p, &mut s, &mut h, 1).unwrap();
                assert_eq!(s.movie.rect.width, -1);
                assert_eq!(s.movie.volume, 0);
                assert!(!h.calls.contains(&"play"));
            },
        );
    }
}

#[test]
fn info_selectors_use_presence_and_fixed_priority_and_no_selector_leaves_storage() {
    for version in VERSIONS {
        fixture(
            version,
            vec![
                (b"MOVIEINFO", vec![]),
                (b"MOVIEINFO", vec![n(b"VOLUME", 0), n(b"PLAY", 0)]),
            ],
            |p| {
                let mut s = state(p, version);
                let mut h = Recording::default();
                run(p, &mut s, &mut h, 0).unwrap();
                assert_eq!(
                    p.variable_mut(&mut s, 1, 0)
                        .unwrap()
                        .flat_value(0)
                        .int()
                        .unwrap(),
                    73
                );
                run(p, &mut s, &mut h, 1).unwrap();
                assert_eq!(
                    p.variable_mut(&mut s, 1, 0)
                        .unwrap()
                        .flat_value(0)
                        .int()
                        .unwrap(),
                    0
                );
            },
        );
    }
    for version in [481, 555] {
        fixture(
            version,
            vec![(
                b"MOVIEINFO",
                vec![(b"CODEC", text(b"clip.ypf"), 3, 0), n(b"PLAY", 0)],
            )],
            |p| {
                let mut s = state(p, version);
                let mut h = Recording::default();
                run(p, &mut s, &mut h, 0).unwrap();
                assert_eq!(h.codecs, 0);
            },
        );
    }
}

#[test]
fn durations_and_generation_checks_keep_old_completions_out_of_replays() {
    for version in VERSIONS {
        fixture(
            version,
            vec![(b"MOVIE", vec![file(), n(b"PLAY", 1)])],
            |p| {
                let mut s = state(p, version);
                let mut h = Recording::default();
                run(p, &mut s, &mut h, 0).unwrap();
                let generation = s.movie.backends[0].generation;
                s.movie.advance(&mut h, 999).unwrap();
                assert!(s.movie.play);
                run(p, &mut s, &mut h, 0).unwrap();
                assert!(s.movie.backends[0].generation > generation);
                s.movie
                    .complete(
                        &mut h,
                        MovieCompletion {
                            backend: MovieBackend::DirectShow,
                            generation,
                            reason: MovieCompletionReason::Complete,
                        },
                    )
                    .unwrap();
                assert!(s.movie.play);
                s.movie.advance(&mut h, 1000).unwrap();
                assert!(!s.movie.play);
                assert!(s.movie.backends[0].file.is_none());
            },
        );
    }
}

#[test]
fn error_abort_does_not_turn_into_a_synthetic_success_at_the_deadline() {
    fixture(555, vec![(b"MOVIE", vec![file(), n(b"PLAY", 1)])], |p| {
        let mut s = state(p, 555);
        let mut h = Recording::default();
        run(p, &mut s, &mut h, 0).unwrap();
        let generation = s.movie.backends[0].generation;
        s.movie
            .complete(
                &mut h,
                MovieCompletion {
                    backend: MovieBackend::DirectShow,
                    generation,
                    reason: MovieCompletionReason::ErrorAbort,
                },
            )
            .unwrap();
        s.movie.advance(&mut h, 2000).unwrap();
        assert!(s.movie.play);
        assert!(s.movie.backends[0].file.is_some());
    });
}

#[test]
fn configuration_uses_the_zero_filled_short_read_and_247_ignores_it() {
    for version in VERSIONS {
        assert_eq!(
            MovieConfig::from_user_settings(version, 800, 600, None).method,
            1
        );
        for bytes in [vec![], vec![0], vec![0, 0, 0, 0], vec![1], vec![2]] {
            let method = MovieConfig::from_user_settings(version, 800, 600, Some(&bytes)).method;
            assert_eq!(
                method,
                if version == 247 || bytes.first().is_some_and(|&b| b != 0) {
                    1
                } else {
                    0
                }
            );
        }
    }
}

#[test]
fn coordinate_arithmetic_keeps_low_words_and_does_not_guard_the_result() {
    assert_eq!(assign(i32::MAX, 1, 1), i32::MIN);
    assert_eq!(assign(1, 2, 2), -1);
    assert_eq!(assign(-17, 3, 4), -5);
    assert_eq!(assign(7, 0, 4), 7);
    assert_eq!(assign(9, 1, 99), 9);
    assert_eq!(assign(-1, i64::MAX, 3), 1);
    assert_eq!(backend_volume(MovieBackend::DirectShow, 0), -10000);
    assert_eq!(backend_volume(MovieBackend::DirectShow, 128), -1204);
    assert_eq!(backend_volume(MovieBackend::DirectShow, 256), 0);
    assert_eq!(backend_volume(MovieBackend::Mci, 1), 3);
    assert_eq!(backend_volume(MovieBackend::Mci, 256), 1000);
}

#[test]
fn movieend_restores_the_default_volume_and_a_repeated_field_takes_its_last_value() {
    for version in VERSIONS {
        fixture(
            version,
            vec![
                (b"MOVIE", vec![n(b"VOLUME", 12), n(b"X", 3), n(b"X", 9)]),
                (b"MOVIEEND", vec![]),
            ],
            |program| {
                let mut state = state(program, version);
                let mut host = Recording::default();
                run(program, &mut state, &mut host, 0).unwrap();
                assert_eq!((state.movie.volume, state.movie.rect.x), (12, 9));
                run(program, &mut state, &mut host, 1).unwrap();
                assert_eq!((state.movie.volume, state.movie.rect.x), (256, 9));
            },
        );
    }
}

#[test]
fn a_live_movie_lasts_its_duration_however_long_opening_takes() {
    for open_cost in [0, 900, 2600] {
        let mut instructions = vec![(b"MOVIE".as_slice(), vec![file(), n(b"PLAY", 1)])];
        for _ in 0..100 {
            // Later commands must not be taken for another start.
            instructions.extend((0..20).map(|_| (b"MOVIEINFO".as_slice(), vec![n(b"PLAY", 0)])));
            instructions.push((b"WAIT", vec![n(b"FRAME", 1)]));
        }
        instructions.push((b"END", vec![]));
        fixture(555, instructions, |program| {
            let mut host = Recording {
                live: Some(0),
                open_cost,
                ..Default::default()
            };
            program
                .run(&mut host, super::super::Limits::default())
                .unwrap();
            let [opened, ended] = host.release_times[..] else {
                panic!("{:?}", host.release_times);
            };
            let lasted = ended - opened - open_cost;
            assert!((1000..1020).contains(&lasted), "{open_cost}: {lasted}");
        });
    }
}

#[test]
fn opening_a_movie_delays_only_its_own_end() {
    let mut movie = MovieRuntime::new(555, MovieConfig::default());
    for (slot, generation) in movie.backends.iter_mut().zip([1, 2]) {
        slot.generation = generation;
        slot.end = Some(1000);
    }
    movie.generation = 2;
    movie.delay_start(300);
    assert_eq!(movie.backends[0].end, Some(1000));
    assert_eq!(movie.backends[1].end, Some(1300));
}

#[test]
fn a_live_completion_is_delivered_on_its_frame_during_a_longer_wait() {
    fixture(
        555,
        vec![
            (b"MOVIE", vec![file(), n(b"PLAY", 1)]),
            (b"WAIT", vec![n(b"FRAME", 40)]),
            (b"END", vec![]),
        ],
        |program| {
            let mut host = Recording {
                live: Some(0),
                duration: Some(100),
                ..Default::default()
            };
            program
                .run(&mut host, super::super::Limits::default())
                .unwrap();
            // Opened at 17 ms, started at 18; frames are 16 ms apart.
            assert_eq!(host.release_times, [17, 130]);
        },
    );
}

#[test]
fn a_failed_open_waits_exactly_one_live_frame() {
    for (fail, frames) in [(false, 1), (true, 2)] {
        fixture(
            555,
            vec![(b"MOVIE", vec![file(), n(b"PLAY", 1)]), (b"END", vec![])],
            |program| {
                let mut host = Recording {
                    live: Some(0),
                    fail,
                    ..Default::default()
                };
                program
                    .run(&mut host, super::super::Limits::default())
                    .unwrap();
                assert_eq!(host.live_frames, frames);
            },
        );
    }
}

#[test]
fn the_movie_wait_is_not_a_click_stop_while_the_movie_plays() {
    for playing in [true, false] {
        fixture(
            555,
            vec![
                (b"MOVIE", vec![file(), n(b"PLAY", i64::from(playing))]),
                (b"WAIT", vec![n(b"FRAME", 1)]),
                (b"LOOPEND", vec![]),
            ],
            |program| {
                let mut host = Recording {
                    stop_at_click: true,
                    ..Default::default()
                };
                // Past the wait, LOOPEND without a loop ends the run.
                let result = program.run(&mut host, super::super::Limits::default());
                assert_eq!(
                    matches!(result, Ok(super::super::Stop::ClickWait)),
                    !playing
                );
            },
        );
    }
}

#[test]
fn movieinfo_returns_the_stored_value_of_its_first_selector() {
    let order: [&'static [u8]; 6] = [b"PLAY", b"X", b"Y", b"SX", b"SY", b"VOLUME"];
    let values = [1, 3, 4, 50, 60, 100];
    for version in VERSIONS {
        let single = order.map(|name| (b"MOVIEINFO".as_slice(), vec![n(name, 0)]));
        // All later selectors are present as well, in reverse order.
        let several = (0..6).map(|i| {
            (
                b"MOVIEINFO".as_slice(),
                order[i..].iter().rev().map(|&name| n(name, 1)).collect(),
            )
        });
        fixture(version, single.into_iter().chain(several).collect(), |p| {
            let mut s = state(p, version);
            // The byte is the script's, not the decoder's: nothing is playing.
            s.movie.play = true;
            s.movie.volume = 100;
            s.movie.rect = MovieRect {
                x: 3,
                y: 4,
                width: 50,
                height: 60,
            };
            let mut h = Recording::default();
            for index in 0..12 {
                run(p, &mut s, &mut h, index).unwrap();
                let value = p.variable_mut(&mut s, 1, 0).unwrap().flat_value(0);
                assert_eq!(value.int().unwrap(), values[index % 6], "{version} {index}");
            }
            assert!(h.calls.is_empty());
        });
    }
}

#[test]
fn movieinfo_guards_its_selectors_and_method_before_changing_anything() {
    for version in VERSIONS {
        fixture(
            version,
            vec![
                (b"MOVIEINFO", vec![n(b"PLAY", 2)]),
                (b"MOVIEINFO", vec![n(b"X", -1)]),
            ],
            |p| {
                let mut s = state(p, version);
                let mut h = Recording::default();
                for index in 0..2 {
                    assert!(run(p, &mut s, &mut h, index).is_err());
                }
            },
        );
    }
    for version in [247, 290] {
        fixture(
            version,
            vec![(b"MOVIE", vec![n(b"X", 5), n(b"METHOD", 2)])],
            |p| {
                let mut s = state(p, version);
                assert!(run(p, &mut s, &mut Recording::default(), 0).is_err());
                assert_eq!((s.movie.rect.x, s.movie.method), (0, 1));
            },
        );
    }
}

#[test]
fn play_zero_clears_the_byte_and_stops_only_the_selected_backend() {
    for version in VERSIONS {
        fixture(
            version,
            vec![
                (b"MOVIE", vec![file(), n(b"PLAY", 1)]),
                (b"MOVIE", vec![n(b"PLAY", 0)]),
            ],
            |p| {
                let mut s = state(p, version);
                let mut h = Recording::default();
                run(p, &mut s, &mut h, 0).unwrap();
                assert!(s.movie.play);
                run(p, &mut s, &mut h, 1).unwrap();
                assert!(!s.movie.play);
                assert_eq!(h.released, [MovieBackend::DirectShow]);
            },
        );
    }
}

#[test]
fn each_failure_reports_its_own_native_diagnostic() {
    for version in VERSIONS {
        let code = |method: u8, first: Vec<Field>, missing: bool| {
            let mut h = Recording {
                missing,
                fail: true,
                ..Default::default()
            };
            let mut found = None;
            fixture(version, vec![(b"MOVIE", first)], |p| {
                let mut s = state(p, version);
                s.movie.method = method;
                found = Some((run(p, &mut s, &mut h, 0).ok(), s.movie.volume));
            });
            (found.unwrap(), h.diagnostics)
        };
        let all = || vec![file(), n(b"VOLUME", 7), n(b"PLAY", 1)];
        let missing = code(1, all(), true);
        if version == 555 {
            assert_eq!(missing, ((Some(false), 256), vec![]));
        } else {
            assert_eq!(missing, ((None, 256), vec![(0x1967c, true)]), "{version}");
        }
        let empty = code(1, vec![n(b"PLAY", 1)], false);
        assert_eq!(empty, ((Some(true), 256), vec![(0x18c86, false)]));
        let open = code(1, all(), false);
        assert_eq!(open, ((Some(true), 7), vec![(0x18c90, false)]));
        // 247 opens the MCI window with FILE; later versions with PLAY.
        let mci = code(0, all(), false);
        assert_eq!(mci, ((Some(false), 7), vec![]), "{version}");
    }
    // 247 MCI has no window to play in before the first FILE.
    fixture(247, vec![(b"MOVIE", vec![n(b"PLAY", 1)])], |p| {
        let mut s = state(p, 247);
        s.movie.method = 0;
        let mut h = Recording {
            fail: true,
            ..Default::default()
        };
        assert!(run(p, &mut s, &mut h, 0).unwrap());
        assert!(h.diagnostics.is_empty() && !s.movie.play);
    });
}

#[test]
fn a_247_mci_window_without_media_still_takes_volume_and_play() {
    fixture(
        247,
        vec![
            (b"MOVIE", vec![file(), n(b"PLAY", 1)]),
            (b"MOVIE", vec![file(), n(b"VOLUME", 7)]),
            (b"MOVIE", vec![n(b"PLAY", 1)]),
        ],
        |p| {
            let mut s = state(p, 247);
            s.movie.method = 0;
            let mut h = Recording::default();
            run(p, &mut s, &mut h, 0).unwrap();
            h.fail = true;
            assert!(!run(p, &mut s, &mut h, 1).unwrap());
            assert_eq!((s.movie.play, s.movie.volume), (false, 7));
            assert!(!run(p, &mut s, &mut h, 2).unwrap());
            assert!(s.movie.play && !s.movie.has_playback());
            // Nothing plays, so nothing ends it.
            s.movie.advance(&mut h, i64::MAX).unwrap();
            assert!(s.movie.play);
        },
    );
}

#[test]
fn movieend_releases_only_the_selected_backend_and_247_mci_keeps_the_ds_name() {
    for version in VERSIONS {
        for method in [0, 1] {
            fixture(
                version,
                vec![
                    (b"MOVIE", vec![file(), n(b"X", 5), n(b"SX", 40)]),
                    (b"MOVIEEND", vec![]),
                ],
                |p| {
                    let mut s = state(p, version);
                    let mut h = Recording::default();
                    run(p, &mut s, &mut h, 0).unwrap();
                    s.movie.method = method;
                    let rect = s.movie.rect;
                    run(p, &mut s, &mut h, 1).unwrap();
                    let backend = [MovieBackend::Mci, MovieBackend::DirectShow][method as usize];
                    assert_eq!(h.released, [backend]);
                    assert_eq!(s.movie.rect, rect);
                    let kept = version == 247 && method == 0;
                    assert_eq!(s.movie.filename.is_some(), kept, "{version} {method}");
                },
            );
        }
    }
}

#[test]
fn an_abort_by_the_user_completes_and_only_directshow_releases_itself() {
    for reason in [
        MovieCompletionReason::Complete,
        MovieCompletionReason::UserAbort,
    ] {
        for method in [0, 1] {
            fixture(555, vec![(b"MOVIE", vec![file(), n(b"PLAY", 1)])], |p| {
                let mut s = state(p, 555);
                s.movie.method = method;
                let mut h = Recording::default();
                run(p, &mut s, &mut h, 0).unwrap();
                h.released.clear();
                let backend = s.movie.backend();
                let generation = s.movie.generation;
                s.movie
                    .complete(
                        &mut h,
                        MovieCompletion {
                            backend,
                            generation,
                            reason,
                        },
                    )
                    .unwrap();
                assert!(!s.movie.play);
                let released = [vec![], vec![MovieBackend::DirectShow]];
                assert_eq!(h.released, released[method as usize]);
            });
        }
    }
}

#[test]
fn volume_reaches_the_host_raw_and_in_the_units_of_its_backend() {
    for (method, volume, native) in [
        (1, 256, 0),
        (1, 128, -1204),
        (1, 1, -9632),
        (1, 0, -10000),
        (0, 256, 1000),
        (0, 129, 503),
        (0, 0, 0),
    ] {
        fixture(555, vec![(b"MOVIE", vec![n(b"VOLUME", volume)])], |p| {
            let mut s = state(p, 555);
            s.movie.method = method;
            let mut h = Recording::default();
            run(p, &mut s, &mut h, 0).unwrap();
            assert_eq!(h.volumes, [(volume as i32, native)]);
        });
    }
}

#[test]
fn a_negative_duration_is_a_host_error() {
    for method in [0, 1] {
        for version in [247, 555] {
            fixture(
                version,
                vec![(b"MOVIE", vec![file(), n(b"PLAY", 1)])],
                |p| {
                    let mut s = state(p, version);
                    s.movie.method = method;
                    let mut h = Recording {
                        duration: Some(-1),
                        ..Default::default()
                    };
                    assert!(run(p, &mut s, &mut h, 0).is_err());
                },
            );
        }
    }
}
