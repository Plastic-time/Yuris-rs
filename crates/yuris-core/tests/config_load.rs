use std::cell::Cell;
use std::collections::HashMap;
use std::io;

use yuris_core::vm::{
    Effect, Error, Host, Limits, Program, Site, Stop, VariableView, WaitCheckpoint,
};
use yuris_core::ybn::{
    Argument, Command, CommandArgument, Commands, Label, Labels, Script, Variable, VariableInitial,
    VariableScope, Variables,
};

const COUNT: usize = 256 * 256;

fn token(kind: u8, bytes: &[u8]) -> Vec<u8> {
    let mut result = vec![kind];
    result.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
    result.extend_from_slice(bytes);
    result
}

fn integer(value: i64) -> Vec<u8> {
    token(b'L', &value.to_le_bytes())
}

fn variable(kind: u8) -> Vec<u8> {
    token(kind, b"@\x95\x04")
}

fn cell(row: i64, column: i64) -> Vec<u8> {
    let mut bytes = variable(b'V');
    bytes.extend(integer(row));
    bytes.extend(integer(column));
    bytes.extend(token(b')', &[0]));
    bytes
}

fn program_bytes(file: &[u8], dno: Vec<u8>, destination: Vec<u8>, accumulate: bool) -> Vec<u8> {
    let mut quoted = vec![b'"'];
    quoted.extend_from_slice(file);
    quoted.push(b'"');
    let mut steps = vec![
        (
            0u8,
            vec![
                (0u16, 3u8, 0u8, token(b'M', &quoted)),
                (2, 1, 0, dno),
                (3, 1, 0, destination),
            ],
        ),
        (2, vec![(0, 1, 0, integer(1))]),
    ];
    if accumulate {
        steps.extend([
            (1, vec![(0, 1, 1, cell(141, 1)), (1, 1, 0, integer(1))]),
            (1, vec![(0, 1, 1, cell(141, 3)), (1, 1, 0, integer(17))]),
            (2, vec![(0, 1, 0, integer(1))]),
        ]);
    }
    steps.push((3, vec![]));
    let count = steps.len() as u32;
    let mut code = Vec::new();
    let mut arguments = Vec::new();
    let mut data = Vec::new();
    for (command, fields) in steps {
        code.extend_from_slice(&[command, fields.len() as u8, 0, 0]);
        for (name, kind, assignment, payload) in fields {
            arguments.extend_from_slice(&name.to_le_bytes());
            arguments.extend_from_slice(&[kind, assignment]);
            arguments.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            arguments.extend_from_slice(&(data.len() as u32).to_le_bytes());
            data.extend(payload);
        }
    }
    let mut bytes = b"YSTB".to_vec();
    bytes.extend_from_slice(&555u32.to_le_bytes());
    for value in [
        count,
        code.len() as u32,
        arguments.len() as u32,
        data.len() as u32,
        count * 4,
        0,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend(code);
    bytes.extend(arguments);
    bytes.extend(data);
    bytes.resize(bytes.len() + count as usize * 4, 0);
    bytes
}

fn config(values: &[i64]) -> Vec<u8> {
    assert_eq!(values.len(), COUNT);
    let mut raw = Vec::new();
    for word in [1u32, 2, 256, 256, (COUNT * 8) as u32] {
        raw.extend_from_slice(&word.to_le_bytes());
    }
    for value in values {
        raw.extend_from_slice(&value.to_le_bytes());
    }
    let mut packed = Vec::new();
    let mut length = raw.len();
    while length >= 128 {
        packed.push((length as u8 & 127) | 128);
        length >>= 7;
    }
    packed.push(length as u8);
    packed.push(248); // One literal with a three-byte length extension.
    packed.extend_from_slice(&((raw.len() - 1) as u32).to_le_bytes()[..3]);
    packed.extend_from_slice(&raw);
    let mut bytes = vec![0; 0x1010];
    bytes[..4].copy_from_slice(b"YSSD");
    bytes[4..8].copy_from_slice(&0x1e0u32.to_le_bytes());
    bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
    bytes[12..16].copy_from_slice(&1024u32.to_le_bytes());
    bytes[16..20].copy_from_slice(&0x1010u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&1173u16.to_le_bytes());
    bytes.extend_from_slice(&(packed.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    bytes.extend(packed);
    bytes
}

#[derive(Default)]
struct Probe {
    data: Option<Vec<u8>>,
    config_calls: Cell<usize>,
    fallback_calls: usize,
    points: Vec<(WaitCheckpoint, Vec<i64>)>,
    stop_at: usize,
    extended_calls: usize,
}

impl Host for Probe {
    fn extended_timers(&mut self) -> io::Result<()> {
        self.extended_calls += 1;
        Ok(())
    }
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn config_data(&self) -> Option<&[u8]> {
        self.config_calls.set(self.config_calls.get() + 1);
        self.data.as_deref()
    }

    fn effect(&mut self, command: &Command<'_>, _: &Script, _: &[Argument]) -> Effect {
        if command.name == b"LOAD" {
            self.fallback_calls += 1;
            Effect::IntegerResult(0)
        } else {
            Effect::Unsupported
        }
    }

    fn before_wait(
        &mut self,
        point: WaitCheckpoint,
        variables: &dyn VariableView,
    ) -> io::Result<bool> {
        let mut values = Vec::with_capacity(COUNT);
        for row in 0..256 {
            for column in 0..256 {
                values.push(variables.integer(1, 1173, &[row, column])?);
            }
        }
        self.points.push((point, values));
        Ok(self.points.len() < self.stop_at)
    }
}

fn run(
    file: &[u8],
    dno: i64,
    destination: Vec<u8>,
    data: Option<Vec<u8>>,
    accumulate: bool,
) -> (Result<Stop, Error>, Probe) {
    run_expression(file, integer(dno), destination, data, accumulate)
}

fn run_expression(
    file: &[u8],
    dno: Vec<u8>,
    destination: Vec<u8>,
    data: Option<Vec<u8>>,
    accumulate: bool,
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
    let commands = Commands {
        reserved: 0,
        commands: vec![
            definition(b"LOAD", &[b"FILE", b"ID", b"DNO", b"LET"]),
            definition(b"LET", &[b"LET", b"SET"]),
            definition(b"WAIT", &[b"FRAME"]),
            definition(b"END", &[]),
        ],
        trailing: &[],
    };
    let scripts = HashMap::from([(
        1,
        Script::read(
            program_bytes(file, dno, destination, accumulate),
            &commands,
            Some(0),
        )
        .unwrap(),
    )]);
    let labels = Labels {
        buckets: [0; 256],
        labels: vec![Label {
            name: b"SYSTEM_START",
            checksum: 0,
            instruction: 0,
            script_id: 1,
            if_depth: 0,
            loop_depth: 0,
        }],
    };
    let variables = Variables {
        variables: vec![Variable {
            scope: VariableScope::Global,
            extension: 1,
            script_id: 0,
            slot: 1173,
            dimensions: vec![256, 256],
            initial: VariableInitial::Integer(7),
        }],
    };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    let mut probe = Probe {
        data,
        stop_at: if accumulate { 2 } else { 1 },
        ..Probe::default()
    };
    let stop = program.run(&mut probe, Limits::default());
    (stop, probe)
}

#[test]
fn a_host_without_a_config_snapshot_keeps_load_operands_unevaluated() {
    let mut timer = token(b'V', b"@\x01\x00");
    timer.extend(integer(2));
    timer.extend(token(b')', &[0]));
    for dno in [timer, token(b'H', b"@\xe8\xfd")] {
        let (stop, probe) = run_expression(b"other.sd", dno, variable(b'v'), None, false);
        assert_eq!(stop.unwrap(), Stop::Checkpoint);
        assert_eq!(probe.extended_calls, 0);
        assert_eq!(probe.fallback_calls, 1);
    }
}

fn assert_matrix(actual: &[i64], expected: &[i64]) {
    assert_eq!(actual.len(), COUNT);
    assert_eq!(expected.len(), COUNT);
    for (index, (&actual, &expected)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(actual, expected, "cell [{},{}]", index / 256, index % 256);
    }
}

#[test]
fn config_load_restores_the_matrix_before_script_accumulation() {
    let mut values = vec![0; COUNT];
    values[0] = -17;
    values[256 + 2] = 0x1122_3344_5566_7788;
    values[2 * 256 + 1] = -0x0102_0304_0506_0708;
    values[255 * 256 + 255] = i64::MIN;
    values[141 * 256 + 1] = 41;
    values[141 * 256 + 3] = 900;
    let (stop, probe) = run(b"config.sd", 1, variable(b'v'), Some(config(&values)), true);
    assert_eq!(stop.unwrap(), Stop::Checkpoint);
    assert_eq!(probe.points.len(), 2);
    assert_matrix(&probe.points[0].1, &values);
    assert_ne!(probe.points[0].1[256 + 2], probe.points[0].1[2 * 256 + 1]);
    values[141 * 256 + 1] += 1;
    values[141 * 256 + 3] += 17;
    assert_matrix(&probe.points[1].1, &values);
    assert_eq!(probe.points[1].1[141 * 256 + 1], 42);
    assert_eq!(probe.points[1].1[141 * 256 + 3], 917);
    assert_eq!(probe.config_calls.get(), 1);
    assert_eq!(probe.fallback_calls, 0);
}

#[test]
fn other_load_forms_keep_the_existing_fallback() {
    for (file, dno, destination, cell_only) in [
        (b"config.sd".as_slice(), 2, variable(b'v'), false),
        (b"other.sd", 1, variable(b'v'), false),
        (b"config.sd", 1, cell(1, 2), true),
    ] {
        let (stop, probe) = run(
            file,
            dno,
            destination,
            Some(config(&vec![19; COUNT])),
            false,
        );
        assert_eq!(stop.unwrap(), Stop::Checkpoint);
        assert_eq!(probe.config_calls.get(), 1);
        assert_eq!(probe.fallback_calls, 1);
        let mut expected = vec![if cell_only { 7 } else { 0 }; COUNT];
        if cell_only {
            expected[256 + 2] = 0;
        }
        assert_matrix(&probe.points[0].1, &expected);
    }
}

#[test]
fn corrupt_config_returns_an_error_without_exposing_payload() {
    let payload = b"synthetic-payload-marker";
    let (stop, probe) = run(
        b"config.sd",
        1,
        variable(b'v'),
        Some(payload.to_vec()),
        false,
    );
    let error = stop.expect_err("a selected corrupt config must fail");
    let message = error.to_string();
    assert!(!message.contains("synthetic-payload-marker"));
    assert_eq!(probe.config_calls.get(), 1);
    assert_eq!(probe.fallback_calls, 0);
    assert!(probe.points.is_empty());
}
