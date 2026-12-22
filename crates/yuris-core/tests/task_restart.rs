use std::collections::HashMap;
use std::io;

use yuris_core::vm::{
    Effect, Error, Fault, Host, INPUT_KEYS, InputFrame, Limits, Program, Site, Stop, Time,
};
use yuris_core::ybn::{
    Argument, Command, CommandArgument, Commands, Label, Labels, Script, Variables,
};

fn token(kind: u8, bytes: &[u8]) -> Vec<u8> {
    [
        vec![kind],
        (bytes.len() as u16).to_le_bytes().to_vec(),
        bytes.to_vec(),
    ]
    .concat()
}

fn integer(value: i64) -> Vec<u8> {
    token(b'L', &value.to_le_bytes())
}

fn string(value: &[u8]) -> Vec<u8> {
    token(b'M', &[b"\"", value, b"\""].concat())
}

#[derive(Default)]
struct Probe {
    headless: bool,
    inputs: u64,
    markers: Vec<(u64, u64)>,
    instructions: Vec<u64>,
}

impl Host for Probe {
    fn real_time(&self) -> bool {
        !self.headless
    }

    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn instruction(&mut self, site: Site, command: &Command<'_>) -> io::Result<()> {
        self.instructions.push((site.offset - 32) / 4);
        if command.name == b"SHAKE" {
            self.markers.push(((site.offset - 32) / 4, self.inputs));
        }
        Ok(())
    }

    fn effect(&mut self, _: &Command<'_>, _: &Script, _: &[Argument]) -> Effect {
        Effect::Ignore
    }

    fn poll_time(&mut self) -> io::Result<Option<Time>> {
        let ms = (self.inputs * 1000 / 60) as i64;
        Ok(Some(Time {
            elapsed_ms: ms,
            game_ms: ms,
            system_ms: ms,
        }))
    }

    fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
        self.inputs += 1;
        assert!(self.inputs <= 5, "synthetic tasks must finish promptly");
        let ms = (self.inputs * 1000 / 60) as i64;
        Ok(Some(InputFrame {
            time: Time {
                elapsed_ms: ms,
                game_ms: ms,
                system_ms: ms,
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
}

fn run(restart: i64, cutoff: Option<i64>, millis: bool) -> Probe {
    run_expression(integer(restart), cutoff, millis)
}

fn run_expression(restart: Vec<u8>, cutoff: Option<i64>, millis: bool) -> Probe {
    run_scenario(restart, cutoff, millis, false)
}

fn run_scenario(restart: Vec<u8>, cutoff: Option<i64>, millis: bool, wait_again: bool) -> Probe {
    let (stop, probe) = execute_scenario(restart, cutoff, millis, wait_again);
    assert_eq!(stop.unwrap(), Stop::End);
    probe
}

fn execute_scenario(
    restart: Vec<u8>,
    cutoff: Option<i64>,
    millis: bool,
    wait_again: bool,
) -> (Result<Stop, Error>, Probe) {
    execute_mode_scenario(555, true, restart, cutoff, millis, wait_again)
}

fn execute_mode_scenario(
    version: u32,
    live: bool,
    restart: Vec<u8>,
    cutoff: Option<i64>,
    millis: bool,
    wait_again: bool,
) -> (Result<Stop, Error>, Probe) {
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
            definition(b"TASK", &[b"ID", b"#", b"Z", b"RESTART"]),
            definition(b"WAIT", &[b"FRAME", b"TIME"]),
            definition(b"RETURN", &[]),
            definition(b"SHAKE", &[]),
        ],
        trailing: &trailing,
    };
    let mut restart_fields = vec![(3u16, restart)];
    if let Some(cutoff) = cutoff {
        restart_fields.push((2, integer(cutoff)));
    }
    let mut steps = vec![
        (
            0,
            vec![
                (0, string(b"high")),
                (1, string(b"HIGH")),
                (2, integer(200)),
            ],
        ),
        (
            0,
            vec![(0, string(b"low")), (1, string(b"LOW")), (2, integer(10))],
        ),
        (0, restart_fields),
        (3, vec![]),
        (1, vec![(0, integer(1))]),
        (3, vec![]),
        (2, vec![]),
        (1, vec![(0, integer(2))]),
        (3, vec![]),
        (2, vec![]),
        (
            1,
            vec![(u16::from(millis), integer(if millis { 50 } else { 2 }))],
        ),
        (3, vec![]),
        (2, vec![]),
    ];
    let extra = if wait_again { 2 } else { 0 };
    if wait_again {
        steps.splice(6..6, [(1, vec![(0, integer(1))]), (3, vec![])]);
    }
    let count = steps.len() as u32;
    let mut code = Vec::new();
    let mut arguments = Vec::new();
    let mut data = Vec::new();
    for (opcode, fields) in steps {
        code.extend([opcode, fields.len() as u8, 0, 0]);
        for (id, bytes) in fields {
            arguments.extend(id.to_le_bytes());
            arguments.extend([if bytes[0] == b'M' { 3 } else { 1 }, 0]);
            arguments.extend((bytes.len() as u32).to_le_bytes());
            arguments.extend((data.len() as u32).to_le_bytes());
            data.extend(bytes);
        }
    }
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(version.to_le_bytes());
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
    let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
    let labels = Labels {
        buckets: [0; 256],
        labels: [
            (b"SYSTEM_START".as_slice(), 0),
            (b"HIGH", 7 + extra),
            (b"LOW", 10 + extra),
        ]
        .into_iter()
        .map(|(name, instruction)| Label {
            name,
            checksum: 0,
            instruction,
            script_id: 1,
            if_depth: 0,
            loop_depth: 0,
        })
        .collect(),
    };
    let variables = Variables { variables: vec![] };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    let mut probe = Probe {
        headless: !live,
        ..Probe::default()
    };
    let stop = program.run(&mut probe, Limits::default());
    (stop, probe)
}

#[test]
fn headless_555_restart_checks_presence_including_zero() {
    let mut instructions = Vec::new();
    for restart in [0, 1] {
        let (stop, probe) =
            execute_mode_scenario(555, false, integer(restart), Some(100), false, false);
        assert_eq!(stop.unwrap(), Stop::End);
        assert_eq!(&probe.instructions[..5], [0, 1, 2, 3, 4]);
        assert_eq!(probe.markers, [(3, 0), (5, 0), (11, 0), (8, 0)]);
        instructions.push(probe.instructions);
    }
    assert_eq!(instructions[0], instructions[1]);
}

#[test]
fn live_500_restart_checks_presence_and_finishes_the_command_chain() {
    for restart in [0, 1] {
        let (stop, probe) =
            execute_mode_scenario(500, true, integer(restart), Some(100), false, false);
        assert_eq!(stop.unwrap(), Stop::End);
        // LOW takes the place that the first pass has left. The repeated pass
        // runs HIGH and ends the FRAME=1 wait of SYSTEM.
        assert_eq!(&probe.instructions[..9], [0, 1, 2, 3, 4, 10, 7, 5, 6]);
        assert_eq!(probe.markers[..2], [(3, 1), (5, 1)]);
    }
}

#[test]
fn restart_finishes_the_command_chain_then_revisits_only_tasks_within_z() {
    let probe = run(1, Some(100), false);
    assert_eq!(&probe.instructions[..5], [0, 1, 2, 3, 4]);
    // LOW starts in the first pass and HIGH, above Z, in the next input.
    assert_eq!(probe.markers, [(3, 1), (5, 1), (11, 2), (8, 4)]);
    assert_eq!(probe.inputs, 4);
}

#[test]
fn a_present_zero_restart_operand_also_requests_another_pass() {
    assert_eq!(
        run(0, Some(100), false).markers,
        [(3, 1), (5, 1), (11, 2), (8, 4)]
    );
}

#[test]
fn restart_without_z_revisits_the_whole_task_list() {
    assert_eq!(
        run(1, None, false).markers,
        [(3, 1), (5, 1), (11, 2), (8, 3)]
    );
}

#[test]
fn another_pass_keeps_millisecond_deadlines_and_the_input_clock() {
    let probe = run(1, Some(100), true);
    assert_eq!(probe.markers, [(3, 1), (5, 1), (8, 4), (11, 4)]);
    assert_eq!(probe.inputs, 4);
}

#[test]
fn a_present_restart_expression_is_evaluated_before_the_pass_request() {
    // 555 uses presence, but an invalid provided value must still stop execution.
    let expression = token(b'H', b"@\xe8\xfd");
    let (stop, probe) = execute_scenario(expression, Some(100), false, false);
    assert!(
        matches!(
            stop,
            Err(Error {
                fault: Fault::Variable(65000),
                ..
            })
        ),
        "{stop:?}"
    );
    assert_eq!(probe.instructions, [0, 1, 2]);
    assert!(probe.markers.is_empty());
}

#[test]
fn a_resumed_task_waits_for_new_input_after_yielding_again_in_the_same_pass() {
    let probe = run_scenario(integer(1), Some(100), false, true);
    assert_eq!(probe.markers, [(3, 1), (5, 1), (7, 2), (13, 2), (10, 4)]);
    assert_eq!(probe.inputs, 4);
}

#[test]
fn live_555_system_runs_before_a_ready_lower_z_child() {
    let (stop, probe) = execute_mode_scenario(555, true, integer(1), None, false, true);
    assert_eq!(stop.unwrap(), Stop::End);
    assert_eq!(probe.markers, [(3, 1), (5, 1), (7, 2), (13, 2), (10, 3)]);
}
