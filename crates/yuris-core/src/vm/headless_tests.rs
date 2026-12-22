use super::*;
use crate::ybn::CommandArgument;

#[derive(Default)]
struct MixedHeadlessRound {
    frames: Vec<i64>,
    frame_goal: usize,
    text_polls: Vec<i64>,
    click_at_250: bool,
    legacy_button: bool,
    paint_ends: bool,
    paints: usize,
    long_paint_290: bool,
    paint_tail_wait_clocks: Vec<i64>,
    future_paints: usize,
}

impl Host for MixedHeadlessRound {
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn draws(&self) -> bool {
        true
    }

    fn real_time(&self) -> bool {
        false
    }

    fn native_text_frame(&mut self, clock: i64, _: bool, _: bool) -> io::Result<u8> {
        self.text_polls.push(clock);
        assert!(
            self.text_polls.len() <= 8,
            "synthetic text waits must stop promptly"
        );
        Ok(if self.click_at_250 && clock >= FRAME_MS {
            2
        } else {
            1
        })
    }

    fn stop_at_click(&self) -> bool {
        self.click_at_250 || self.legacy_button
    }

    fn headless_frame(&mut self, clock: i64) -> io::Result<bool> {
        self.frames.push(clock);
        assert!(
            self.frames.len() <= 8,
            "synthetic frame capture must stop promptly"
        );
        Ok(self.frames.len() == self.frame_goal)
    }

    fn before_wait(&mut self, point: WaitCheckpoint, _: &dyn VariableView) -> io::Result<bool> {
        if self.long_paint_290 && self.paints == 1_100 && self.paint_tail_wait_clocks.is_empty() {
            self.paint_tail_wait_clocks.push(point.game_ms);
        }
        Ok(true)
    }

    fn instruction(&mut self, _: Site, command: &Command<'_>) -> io::Result<()> {
        if command.name == b"DEBUGLIST" {
            self.future_paints += 1;
        }
        Ok(())
    }

    fn effect(&mut self, command: &Command<'_>, _: &Script, _: &[Argument]) -> Effect {
        if command.name == b"SHAKE" {
            self.paints += 1;
        }
        Effect::Ignore
    }
}

fn run_mixed_headless_round(host: &mut MixedHeadlessRound) -> Stop {
    let version = if host.long_paint_290 { 290u32 } else { 481 };
    let definition = |name, fields: &[&'static [u8]]| Command {
        name,
        arguments: fields
            .iter()
            .map(|&name| CommandArgument {
                name,
                type_code: 0,
                flags: 0,
            })
            .collect(),
    };
    let trailing = [0; 37 + 256];
    let commands = Commands {
        reserved: 0,
        commands: vec![
            definition(b"TASK", &[b"ID", b"#", b"Z"]),
            definition(b"RETURNCODE", &[]),
            definition(b"END", &[]),
            definition(b"WAIT", &[b"TIME"]),
            definition(b"SHAKE", &[]),
            definition(b"LOOPEND", &[]),
            definition(b"DEBUGLIST", &[]),
        ],
        trailing: &trailing,
    };
    let integer = |value: i64| [b"L\x08\0".as_slice(), &value.to_le_bytes()].concat();
    let string = |value: &[u8]| {
        [
            vec![b'M'],
            ((value.len() + 2) as u16).to_le_bytes().to_vec(),
            vec![b'"'],
            value.to_vec(),
            vec![b'"'],
        ]
        .concat()
    };
    // SYSTEM stays in text wait. The lower-Z paint task is due at 250ms.
    let mut steps = vec![
        (
            0,
            vec![
                (0u16, string(b"paint")),
                (1, string(b"PAINT")),
                (2, integer(0)),
            ],
        ),
        (1, vec![]),
        (2, vec![]),
        (3, vec![(0, integer(FRAME_MS))]),
        (4, vec![]),
        (3, vec![(0, integer(FRAME_MS))]),
        (2, vec![]),
    ];
    if host.paint_ends {
        steps[5] = (2, vec![]);
    }
    if host.legacy_button {
        steps[1] = (3, vec![(0, integer(FRAME_MS))]);
        steps[2] = (3, vec![(0, integer(FRAME_MS))]);
        // The recognised button waiter is WAIT followed by LOOPEND. Capture
        // stops there, so the synthetic loop body is never entered.
        steps.insert(3, (5, vec![]));
    }
    if host.long_paint_290 {
        // Both ordinary tasks first yield at time 0. Only paint is due at 250ms.
        steps = vec![
            (
                0,
                vec![
                    (0, string(b"paint")),
                    (1, string(b"PAINT")),
                    (2, integer(0)),
                ],
            ),
            (
                0,
                vec![
                    (0, string(b"future")),
                    (1, string(b"FUTURE")),
                    (2, integer(-1)),
                ],
            ),
            (1, vec![]),
            (2, vec![]),
            (3, vec![(0, integer(FRAME_MS))]),
        ];
        steps.extend((0..1_100).map(|_| (4, vec![])));
        steps.extend([
            (3, vec![(0, integer(FRAME_MS))]),
            (2, vec![]),
            (3, vec![(0, integer(FRAME_MS + 1))]),
            (6, vec![]),
            (3, vec![(0, integer(FRAME_MS))]),
            (2, vec![]),
        ]);
    }
    let mut entries = vec![
        (b"SYSTEM_START".as_slice(), 0),
        (b"PAINT", if host.legacy_button { 4 } else { 3 }),
    ];
    if host.legacy_button {
        entries.push((b"es.CLICKWAIT", 2));
    }
    if host.long_paint_290 {
        entries = vec![
            (b"SYSTEM_START".as_slice(), 0),
            (b"PAINT", 4),
            (b"FUTURE", 1_107),
        ];
    }
    let idle_limit = if host.long_paint_290 { 2_048 } else { 128 };
    run_serialized_headless(host, version, &commands, steps, entries, idle_limit)
}

type HeadlessSteps = Vec<(u8, Vec<(u16, Vec<u8>)>)>;

fn run_serialized_headless(
    host: &mut impl Host,
    version: u32,
    commands: &Commands<'_>,
    steps: HeadlessSteps,
    entries: Vec<(&[u8], u32)>,
    idle_limit: usize,
) -> Stop {
    let count = steps.len() as u32;
    let mut code = Vec::new();
    let mut arguments = Vec::new();
    let mut data = Vec::new();
    let mut addresses = Vec::new();
    for (opcode, fields) in steps {
        addresses.push(code.len() as u32);
        code.extend([opcode, fields.len() as u8, 0, 0]);
        if version == 290 {
            code.extend([0, 0]);
        }
        for (id, bytes) in fields {
            let descriptors = if version == 290 {
                &mut code
            } else {
                &mut arguments
            };
            descriptors.extend(id.to_le_bytes());
            descriptors.extend([
                if commands.commands[usize::from(opcode)].name == b"WORD" {
                    0
                } else if bytes[0] == b'M' || bytes.starts_with(b"H\x03\0$") {
                    3
                } else {
                    1
                },
                0,
            ]);
            descriptors.extend((bytes.len() as u32).to_le_bytes());
            descriptors.extend((data.len() as u32).to_le_bytes());
            data.extend(bytes);
        }
    }
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(version.to_le_bytes());
    if version == 290 {
        // Inline YBN: six-byte instruction headers, interleaved descriptors,
        // and byte addresses for labels. RETURNCODE has no descriptor here.
        bytes.extend((code.len() as u32).to_le_bytes());
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend((32 + code.len() as u32).to_le_bytes());
        bytes.resize(32, 0);
        bytes.extend(code);
        bytes.extend(data);
    } else {
        for word in [
            count,
            code.len() as u32,
            arguments.len() as u32,
            data.len() as u32,
            4 * count,
            0,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(code);
        bytes.extend(arguments);
        bytes.extend(data);
        bytes.resize(bytes.len() + 4 * count as usize, 0);
    }
    let scripts = HashMap::from([(1, Script::read(bytes, commands, Some(0)).unwrap())]);
    let scripted_wait = entries
        .iter()
        .find(|(name, _)| *name == b"es.CLICKWAIT")
        .map(|(_, index)| *index);
    let labels = Labels {
        buckets: [0; 256],
        labels: entries
            .into_iter()
            .map(|(name, instruction)| Label {
                name,
                checksum: 0,
                instruction: if version == 290 {
                    addresses[instruction as usize]
                } else {
                    instruction
                },
                script_id: 1,
                if_depth: 0,
                loop_depth: 0,
            })
            .collect(),
    };
    let variables = Variables { variables: vec![] };
    let program = Program {
        scripts: &scripts,
        commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    if let Some(index) = scripted_wait {
        let interaction = Interaction::new(&program, registers(version).unwrap());
        assert!(
            interaction.requests_button(Pc {
                script: 1,
                index: index as usize
            }),
            "fixture must expose a recognised scripted WAIT/LOOPEND hook"
        );
    }
    program
        .run(
            host,
            Limits {
                idle_instructions: NonZeroUsize::new(idle_limit).unwrap(),
                ..Limits::default()
            },
        )
        .unwrap()
}

#[test]
fn a_headless_capture_finishes_the_due_paint_before_publishing_250ms() {
    let mut host = MixedHeadlessRound {
        frame_goal: 2,
        ..MixedHeadlessRound::default()
    };
    assert_eq!(run_mixed_headless_round(&mut host), Stop::Frame);
    assert!(host.text_polls.contains(&FRAME_MS));
    assert_eq!((host.frames, host.paints), (vec![0, FRAME_MS], 1));
}

#[test]
fn a_click_wait_finishes_the_due_paint_before_stopping_at_250ms() {
    let mut host = MixedHeadlessRound {
        click_at_250: true,
        ..MixedHeadlessRound::default()
    };
    let stop = run_mixed_headless_round(&mut host);
    assert!(host.text_polls.contains(&FRAME_MS));
    assert_eq!((stop, host.paints), (Stop::ClickWait, 1));
}

#[test]
fn a_legacy_button_wait_finishes_the_due_paint_before_stopping() {
    let mut host = MixedHeadlessRound {
        legacy_button: true,
        ..MixedHeadlessRound::default()
    };
    let stop = run_mixed_headless_round(&mut host);
    assert_eq!((stop, host.paints), (Stop::ClickWait, 1));
}

#[test]
fn ending_the_paint_keeps_the_pending_click_capture_reason() {
    let mut host = MixedHeadlessRound {
        click_at_250: true,
        paint_ends: true,
        ..MixedHeadlessRound::default()
    };
    let stop = run_mixed_headless_round(&mut host);
    assert_eq!((stop, host.paints), (Stop::ClickWait, 1));
}

#[test]
fn a_290_pending_click_drain_keeps_250ms_and_does_not_run_251ms_tasks() {
    let mut host = MixedHeadlessRound {
        click_at_250: true,
        long_paint_290: true,
        ..MixedHeadlessRound::default()
    };
    let stop = run_mixed_headless_round(&mut host);
    assert!(host.text_polls.contains(&FRAME_MS));
    assert_eq!(
        (
            stop,
            host.paints,
            host.paint_tail_wait_clocks,
            host.future_paints
        ),
        (Stop::ClickWait, 1_100, vec![FRAME_MS], 0),
    );
}

struct ScriptedTextConsumer {
    words: Vec<Vec<u8>>,
    paints: Vec<Vec<u8>>,
    polls: usize,
    markers: usize,
    marker_sites: Vec<u64>,
    ownership_case: bool,
    completed_frames: usize,
    input_frames: usize,
    output_mode: i64,
    goal: usize,
    scripted_hook: bool,
    live: bool,
}

impl Default for ScriptedTextConsumer {
    fn default() -> Self {
        Self {
            words: Vec::new(),
            paints: Vec::new(),
            polls: 0,
            markers: 0,
            marker_sites: Vec::new(),
            ownership_case: false,
            completed_frames: 0,
            input_frames: 0,
            output_mode: 0,
            goal: 1,
            scripted_hook: true,
            live: false,
        }
    }
}

impl Host for ScriptedTextConsumer {
    fn real_time(&self) -> bool {
        self.live
    }

    fn poll_time(&mut self) -> io::Result<Option<Time>> {
        let clock = (self.input_frames.saturating_sub(1) as i64) * FRAME_MS;
        Ok(Some(Time {
            elapsed_ms: clock,
            game_ms: clock,
            system_ms: clock,
        }))
    }

    fn headless_frame(&mut self, _: i64) -> io::Result<bool> {
        self.completed_frames += 1;
        assert!(
            self.completed_frames <= 16,
            "capture must not spin between tasks"
        );
        Ok(false)
    }

    fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
        self.input_frames += 1;
        assert!(
            self.input_frames <= 8,
            "live positive control must progress"
        );
        let clock = (self.input_frames as i64 - 1) * FRAME_MS;
        Ok(Some(InputFrame {
            time: Time {
                elapsed_ms: clock,
                game_ms: clock,
                system_ms: clock,
            },
            display_size: (800, 600),
            cursors: [(0, 0, false); 4],
            keys: [false; INPUT_KEYS],
            key_pressed: None,
            mouse_pressed: None,
            close_requested: false,
            maximize_requested: None,
            minimize_requested: None,
        }))
    }

    fn instruction(&mut self, site: Site, command: &Command<'_>) -> io::Result<()> {
        if command.name == b"DEBUGLIST" {
            self.markers += 1;
            self.marker_sites.push(site.offset);
        }
        Ok(())
    }

    fn draws(&self) -> bool {
        true
    }

    fn word(&mut self, _: Site, text: &[u8]) -> io::Result<()> {
        self.words.push(text.to_vec());
        Ok(())
    }

    fn native_text_frame(&mut self, _: i64, _: bool, _: bool) -> io::Result<u8> {
        self.polls += 1;
        assert!(self.polls <= 8, "ready mode-zero text must not spin");
        Ok(0)
    }

    fn stop_at_click(&self) -> bool {
        self.words.len() >= self.goal
    }

    fn visual(&mut self, _: Site, command: VisualCommand<'_>) -> io::Result<()> {
        if command.name == b"CGACT" {
            self.paints
                .push(command.operand(b"SETSTR").unwrap().text().unwrap().to_vec());
        }
        Ok(())
    }
}

fn run_scripted_text_consumer(host: &mut ScriptedTextConsumer, consumer: bool) -> Stop {
    let definition = |name, fields: &[&'static [u8]]| Command {
        name,
        arguments: fields
            .iter()
            .map(|&name| CommandArgument {
                name,
                type_code: 0,
                flags: 0,
            })
            .collect(),
    };
    let trailing = [0; 37 + 256];
    let commands = Commands {
        reserved: 0,
        commands: vec![
            definition(b"TASK", &[b"ID", b"#", b"Z"]),
            definition(b"WAIT", &[b"TIME"]),
            definition(b"CGACT", &[b"ID", b"TEXT", b"SETSTR"]),
            definition(b"LOOPEND", &[]),
            definition(b"WORD", &[b""]),
            definition(b"RETURNCODE", &[]),
            definition(b"END", &[]),
            definition(b"TEXT", &[b"OUTPUTMODE"]),
            definition(b"DEBUGLIST", &[]),
        ],
        trailing: &trailing,
    };
    let integer = |n: i64| [b"L\x08\0".as_slice(), &n.to_le_bytes()].concat();
    let string = |s: &[u8]| {
        [
            vec![b'M'],
            ((s.len() + 2) as u16).to_le_bytes().to_vec(),
            vec![b'"'],
            s.to_vec(),
            vec![b'"'],
        ]
        .concat()
    };
    let mut steps = vec![
        (7, vec![(0, integer(host.output_mode))]),
        (
            0,
            vec![
                (0, string(b"producer")),
                (1, string(b"PRODUCER")),
                // Above SYSTEM, which has Z=100.
                (2, integer(200)),
            ],
        ),
        (1, vec![(0, integer(FRAME_MS))]),
        (
            2,
            vec![
                (0, string(b"canvas")),
                (1, integer(1)),
                (2, b"H\x03\0$\x7a\0".to_vec()),
            ],
        ),
        // The live producer starts one pass later and ends the program.
        (
            1,
            vec![(0, integer(if host.live { 8 } else { 1 } * FRAME_MS))],
        ),
        (3, vec![]),
        (6, vec![]),
        (4, vec![(0, b"target".to_vec())]),
        (5, vec![]),
        (8, vec![]),
        (4, vec![(0, b"next".to_vec())]),
        (5, vec![]),
        (6, vec![]),
    ];
    let mut entries = if consumer {
        vec![(b"SYSTEM_START".as_slice(), 0), (b"PRODUCER".as_slice(), 7)]
    } else {
        steps = [
            vec![(7, vec![(0, integer(host.output_mode))])],
            steps.split_off(7),
        ]
        .concat();
        vec![(b"SYSTEM_START".as_slice(), 0)]
    };
    if host.ownership_case {
        assert!(consumer);
        // The target producer first yields with an ordinary WAIT. Another
        // task reaches RETURNCODE before the target's own queue is finished.
        steps = vec![
            (7, vec![(0, integer(0))]),
            (
                0,
                vec![
                    (0, string(b"other")),
                    (1, string(b"OTHER")),
                    (2, integer(300)),
                ],
            ),
            (
                0,
                vec![
                    (0, string(b"producer")),
                    (1, string(b"PRODUCER")),
                    (2, integer(200)),
                ],
            ),
            (1, vec![(0, integer(3 * FRAME_MS))]),
            (
                2,
                vec![
                    (0, string(b"canvas")),
                    (1, integer(1)),
                    (2, b"H\x03\0$\x7a\0".to_vec()),
                ],
            ),
            (1, vec![(0, integer(FRAME_MS))]),
            (3, vec![]),
            (6, vec![]),
            (4, vec![(0, b"target".to_vec())]),
            (1, vec![(0, integer(2 * FRAME_MS))]),
            (8, vec![]),
            (5, vec![]),
            (8, vec![]),
            (4, vec![(0, b"next".to_vec())]),
            (5, vec![]),
            (6, vec![]),
            (1, vec![(0, integer(FRAME_MS))]),
            (5, vec![]),
            (8, vec![]),
            (1, vec![(0, integer(8 * FRAME_MS))]),
            (6, vec![]),
        ];
        entries = vec![(b"SYSTEM_START", 0), (b"PRODUCER", 8), (b"OTHER", 16)];
    }
    if !consumer && host.scripted_hook {
        // Recognised but unreachable: no ordinary context ever runs this waiter.
        steps.extend([(1, vec![(0, integer(FRAME_MS))]), (3, vec![])]);
    }
    if host.scripted_hook {
        entries.push((
            b"es.CLICKWAIT",
            if host.ownership_case {
                5
            } else if consumer {
                4
            } else {
                (steps.len() - 2) as u32
            },
        ));
    } else if consumer {
        steps[5] = (6, vec![]);
    }
    run_serialized_headless(host, 481, &commands, steps, entries, 128)
}

#[test]
fn a_capture_holds_its_target_word_until_the_scripted_consumer_paints_it() {
    let mut host = ScriptedTextConsumer::default();
    let stop = run_scripted_text_consumer(&mut host, true);
    eprintln!(
        "consumer capture: stop={stop:?}, words={:?}, paints={:?}, marker={}",
        host.words, host.paints, host.markers
    );
    assert_eq!(
        (stop, host.words, host.paints, host.markers),
        (
            Stop::ClickWait,
            vec![b"target".to_vec()],
            vec![b"target".to_vec()],
            0
        ),
    );
}

#[test]
fn a_ready_text_stream_without_a_scripted_consumer_still_completes() {
    let mut host = ScriptedTextConsumer {
        scripted_hook: false,
        ..ScriptedTextConsumer::default()
    };
    let stop = run_scripted_text_consumer(&mut host, false);
    assert_eq!(stop, Stop::End);
    assert_eq!(host.words, vec![b"target".to_vec(), b"next".to_vec()]);
    assert!(host.paints.is_empty());
    assert!(host.polls <= 8);
}

#[test]
fn mode_one_ready_text_is_not_held_for_a_legacy_capture() {
    let mut host = ScriptedTextConsumer {
        output_mode: 1,
        ..ScriptedTextConsumer::default()
    };
    let stop = run_scripted_text_consumer(&mut host, true);
    assert_eq!(stop, Stop::ClickWait);
    assert_eq!(host.words, vec![b"target".to_vec(), b"next".to_vec()]);
    assert_eq!(host.markers, 1);
}

#[test]
fn a_ready_capture_without_a_scripted_hook_keeps_its_producer_running() {
    let mut host = ScriptedTextConsumer {
        scripted_hook: false,
        ..ScriptedTextConsumer::default()
    };
    let stop = run_scripted_text_consumer(&mut host, true);
    assert_eq!(stop, Stop::End);
    assert_eq!(host.words, vec![b"target".to_vec(), b"next".to_vec()]);
    assert_eq!(host.markers, 1);
}

#[test]
fn a_ready_capture_before_its_target_keeps_its_producer_running() {
    let mut host = ScriptedTextConsumer {
        goal: 3,
        ..ScriptedTextConsumer::default()
    };
    let stop = run_scripted_text_consumer(&mut host, true);
    assert_eq!(stop, Stop::End);
    assert_eq!(host.words, vec![b"target".to_vec(), b"next".to_vec()]);
    assert_eq!(host.markers, 1);
}

#[test]
fn a_live_ready_producer_is_not_held_for_headless_capture() {
    let mut host = ScriptedTextConsumer {
        live: true,
        ..ScriptedTextConsumer::default()
    };
    let _stop = run_scripted_text_consumer(&mut host, true);
    assert_eq!(host.words, vec![b"target".to_vec(), b"next".to_vec()]);
    assert_eq!(host.markers, 1);
}

#[test]
fn a_recognized_scripted_hook_without_an_ordinary_consumer_does_not_spin() {
    let mut host = ScriptedTextConsumer::default();
    let stop = run_scripted_text_consumer(&mut host, false);
    assert_eq!(stop, Stop::End);
    assert_eq!(
        host.words.first().map(Vec::as_slice),
        Some(b"target".as_slice())
    );
    assert!(host.completed_frames <= 16);
}

#[test]
fn a_target_word_waits_for_its_own_returncode_before_capture_holds_it() {
    let mut host = ScriptedTextConsumer {
        ownership_case: true,
        ..ScriptedTextConsumer::default()
    };
    let stop = run_scripted_text_consumer(&mut host, true);
    eprintln!(
        "owner wait: stop={stop:?}, words={:?}, marker_sites={:?}",
        host.words, host.marker_sites
    );
    assert_eq!(stop, Stop::ClickWait);
    assert!(
        host.marker_sites.contains(&0x48),
        "WORD then WAIT must reach its own RETURNCODE"
    );
    assert!(
        !host.marker_sites.contains(&0x50),
        "the completed target producer must stay held"
    );
    assert_eq!(host.words, vec![b"target".to_vec()]);
}

#[test]
fn an_unrelated_returncode_after_the_target_word_remains_runnable() {
    let mut host = ScriptedTextConsumer {
        ownership_case: true,
        ..ScriptedTextConsumer::default()
    };
    let stop = run_scripted_text_consumer(&mut host, true);
    assert_eq!(stop, Stop::ClickWait);
    assert!(
        host.marker_sites.contains(&0x68),
        "another task must not inherit capture ownership"
    );
    assert!(
        host.marker_sites.contains(&0x48),
        "the target can finish its command queue after WAIT"
    );
}

#[test]
fn hexadecimal_number_reaches_graphics_through_a_typed_call() {
    #[derive(Default)]
    struct ColourHost(Vec<i64>);
    impl Host for ColourHost {
        fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
            Ok(())
        }
        fn visual(&mut self, _: Site, command: VisualCommand<'_>) -> io::Result<()> {
            self.0
                .push(command.operand(b"SET").unwrap().integer().unwrap());
            Ok(())
        }
    }
    let definition = |name, fields: &[&'static [u8]]| Command {
        name,
        arguments: fields
            .iter()
            .map(|&name| CommandArgument {
                name,
                type_code: 0,
                flags: 0,
            })
            .collect(),
    };
    let trailing = [0; 37 + 256];
    let commands = Commands {
        reserved: 0,
        commands: vec![
            definition(b"GOSUB", &[b"#", b"PINT"]),
            definition(b"END", &[]),
            definition(b"CGACT", &[b"ID", b"MEIDO", b"SET"]),
            definition(b"RETURN", &[]),
        ],
        trailing: &trailing,
    };
    let integer = |value: i64| [b"L\x08\0".as_slice(), &value.to_le_bytes()].concat();
    let string = |value: &[u8]| {
        [
            vec![b'M'],
            ((value.len() + 2) as u16).to_le_bytes().to_vec(),
            vec![b'"'],
            value.to_vec(),
            vec![b'"'],
        ]
        .concat()
    };
    let mut colour = string(b"0xa08060");
    colour.extend(b"i\0\0");
    let mut parameter = b"V\x03\0@".to_vec();
    parameter.extend(registers(555).unwrap().parameters.to_le_bytes());
    parameter.extend(integer(1));
    parameter.extend(b")\x01\0\0");
    let steps = vec![
        (0, vec![(0, string(b"COLOUR")), (1, colour)]),
        (1, vec![]),
        (
            2,
            vec![(0, string(b"canvas")), (1, integer(1)), (2, parameter)],
        ),
        (3, vec![]),
    ];
    let mut host = ColourHost::default();
    run_serialized_headless(
        &mut host,
        555,
        &commands,
        steps,
        vec![(b"SYSTEM_START", 0), (b"COLOUR", 2)],
        32,
    );
    assert_eq!(host.0, [0xa08060]);
}
