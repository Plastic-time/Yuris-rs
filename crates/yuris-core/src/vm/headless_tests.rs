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
            descriptors.extend([if bytes[0] == b'M' { 3 } else { 1 }, 0]);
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
    let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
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
    let idle_limit = if host.long_paint_290 { 2_048 } else { 128 };
    let variables = Variables { variables: vec![] };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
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
