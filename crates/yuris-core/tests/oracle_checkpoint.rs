use std::collections::HashMap;
use std::io;

use yuris_core::vm::{Host, Limits, Program, Site, Stop, VariableView, WaitCheckpoint};
use yuris_core::ybn::{
    Command, CommandArgument, Commands, Label, Labels, Script, Variable, VariableInitial,
    VariableScope, Variables,
};

fn token(kind: u8, bytes: &[u8]) -> Vec<u8> {
    let mut result = vec![kind];
    result.extend((bytes.len() as u16).to_le_bytes());
    result.extend(bytes);
    result
}

fn program_bytes(query_system_z: bool) -> Vec<u8> {
    let integer = token(b'H', b"@\xe8\x03");
    let string = token(b'H', b"$\xe9\x03");
    let mut steps = [
        (0, vec![(0u16, integer.clone()), (1, token(b'B', &[7]))]),
        (1, vec![(0, string), (1, token(b'M', b"\"ABC\""))]),
        (2, vec![(0, token(b'B', &[1]))]),
        (0, vec![(0, integer), (1, token(b'B', &[8]))]),
        (2, vec![(0, token(b'B', &[1]))]),
        (3, vec![]),
    ];
    if query_system_z {
        steps[0] = (
            4,
            vec![
                (0, token(b'H', b"@\xe8\x03")),
                (1, token(b'B', &[1])),
                (2, token(b'M', b"\"SYSTEM\"")),
            ],
        );
    }
    let mut code = Vec::new();
    let mut arguments = Vec::new();
    let mut data = Vec::new();
    for (command, fields) in steps {
        code.extend([command, fields.len() as u8, 0, 0]);
        for (name, payload) in fields {
            arguments.extend(name.to_le_bytes());
            let text = command == 1 && name == 1 || command == 4 && name == 2;
            arguments.extend([if text { 3 } else { 2 }, 0]);
            arguments.extend((payload.len() as u32).to_le_bytes());
            arguments.extend((data.len() as u32).to_le_bytes());
            data.extend(payload);
        }
    }
    let mut result = b"YSTB".to_vec();
    result.extend(555u32.to_le_bytes());
    for value in [
        6u32,
        code.len() as u32,
        arguments.len() as u32,
        data.len() as u32,
        24,
        0,
    ] {
        result.extend(value.to_le_bytes());
    }
    result.extend(code);
    result.extend(arguments);
    result.extend(data);
    result.extend([0; 24]);
    result
}

#[derive(Default)]
struct Probe {
    points: Vec<(WaitCheckpoint, i64, Vec<u8>)>,
    stop_at: usize,
    observe_more: bool,
}

impl Host for Probe {
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn before_wait(
        &mut self,
        point: WaitCheckpoint,
        variables: &dyn VariableView,
    ) -> io::Result<bool> {
        if self.observe_more {
            for timer in 2..=4 {
                assert_eq!(variables.integer(1, 1, &[timer])?, point.game_ms);
            }
            assert_eq!(
                variables.integer(1, 1000, &[])?,
                if point.index == 2 { 7 } else { 8 }
            );
        }
        let integer = variables.integer(1, 1000, &[])?;
        let text = variables.bytes(1, 1001, &[], 16)?;
        assert!(variables.integer(1, 1000, &[0; 9]).is_err());
        assert!(variables.bytes(1, 1001, &[], 2).is_err());
        assert_eq!(variables.integer(1, 1000, &[])?, integer);
        self.points.push((point, integer, text));
        Ok(self.points.len() < self.stop_at)
    }
}

fn run(stop_at: usize) -> (Stop, Probe) {
    run_observation(stop_at, false)
}

fn run_observation(stop_at: usize, observe_more: bool) -> (Stop, Probe) {
    run_fixture(stop_at, observe_more, false)
}

fn run_fixture(stop_at: usize, observe_more: bool, query_system_z: bool) -> (Stop, Probe) {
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
            definition(b"INT", &[b"LET", b"SET"]),
            definition(b"STR", &[b"LET", b"SET"]),
            definition(b"WAIT", &[b"FRAME"]),
            definition(b"END", &[]),
            definition(b"TASKINFO", &[b"LET", b"Z", b"ID"]),
        ],
        trailing: &[],
    };
    let scripts = HashMap::from([(
        1,
        Script::read(program_bytes(query_system_z), &commands, Some(0)).unwrap(),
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
            slot: 1000,
            dimensions: vec![],
            initial: VariableInitial::Integer(0),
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
        stop_at,
        observe_more,
        ..Probe::default()
    };
    let stop = program.run(&mut probe, Limits::default()).unwrap();
    (stop, probe)
}

#[test]
fn version_555_system_starts_at_z_100() {
    let (stop, probe) = run_fixture(1, false, true);
    assert_eq!(stop, Stop::Checkpoint);
    assert_eq!(probe.points[0].1, 100);
}

#[test]
fn observed_timer_values_follow_the_checkpoint_clock() {
    let (stop, observed) = run_observation(usize::MAX, true);
    assert_eq!(stop, Stop::End);
    assert_eq!(observed.points.len(), 2);
    assert_eq!(
        observed.points[1].0.game_ms, 250,
        "the timer probe must be nonzero"
    );
}

#[test]
fn a_checkpoint_stops_before_the_wait_or_later_assignments_take_effect() {
    let (stop, probe) = run(1);
    assert_eq!(stop, Stop::Checkpoint);
    assert_eq!(probe.points.len(), 1);
    let (point, value, text) = &probe.points[0];
    assert_eq!(
        (
            point.site.script,
            point.index,
            point.site.offset,
            point.game_ms
        ),
        (1, 2, 0x28, 0)
    );
    assert_eq!(*value, 7);
    assert_eq!(text, b"ABC");
}

#[test]
fn continuing_observation_keeps_the_waits_and_reads_the_next_value() {
    let (stop, probe) = run(usize::MAX);
    assert_eq!(stop, Stop::End);
    assert_eq!(probe.points.len(), 2);
    assert_eq!(
        (
            probe.points[0].0.index,
            probe.points[0].0.game_ms,
            probe.points[0].1
        ),
        (2, 0, 7)
    );
    assert_eq!(
        (
            probe.points[1].0.index,
            probe.points[1].0.game_ms,
            probe.points[1].1
        ),
        (4, 250, 8)
    );
}
