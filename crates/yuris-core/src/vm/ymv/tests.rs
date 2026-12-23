use super::*;
use crate::vm::{Site, Task};
use crate::ybn::{
    Command, CommandArgument, Commands, Labels, Script, Variable, VariableInitial, VariableScope,
    Variables,
};
use std::{collections::HashMap, io};

const VERSIONS: [u32; 3] = [481, 500, 555];
const INFO: YmvInfo = YmvInfo {
    frames: 197,
    width: 401,
    height: 229,
    fps: 31,
};
type Operand = (&'static [u8], Vec<u8>, u8);

fn integer(value: i64) -> Vec<u8> {
    let mut bytes = b"L\x08\0".to_vec();
    bytes.extend(value.to_le_bytes());
    bytes
}

fn floating(value: f64) -> Vec<u8> {
    let mut bytes = b"F\x08\0".to_vec();
    bytes.extend(value.to_le_bytes());
    bytes
}

fn text(value: &[u8]) -> Vec<u8> {
    let mut bytes = vec![b'M'];
    bytes.extend(((value.len() + 2) as u16).to_le_bytes());
    bytes.push(b'"');
    bytes.extend(value);
    bytes.push(b'"');
    bytes
}

fn reference(prefix: u8, slot: u16, indices: Option<&[i64]>) -> Vec<u8> {
    let mut bytes = vec![if indices.is_some() { b'V' } else { b'H' }, 3, 0, prefix];
    bytes.extend(slot.to_le_bytes());
    if let Some(indices) = indices {
        for &index in indices {
            bytes.extend(integer(index));
        }
        bytes.extend(b")\x01\0\0");
    }
    bytes
}

fn definition(name: &'static [u8], type_code: u8, flags: u8) -> CommandArgument<'static> {
    CommandArgument {
        name,
        type_code,
        flags,
    }
}

struct Fixture {
    version: u32,
    commands: Commands<'static>,
    operands: Vec<Operand>,
    variables: Variables<'static>,
}

impl Fixture {
    fn new(version: u32, name: &'static [u8], operands: Vec<Operand>) -> Self {
        // These three layouts are the complete YSCM definitions, including
        // the global 500 INFO/END commands that have no ID argument.
        let mut arguments = Vec::new();
        if version != 500 || name == b"YMV" {
            arguments.push(definition(b"ID", 1, 0));
            if version != 500 {
                arguments.push(definition(b"IDNO", 0, 1));
            }
        }
        match name {
            b"YMV" => {
                arguments.push(definition(b"FILE", 1, 0));
                arguments.push(definition(b"FRAME", 0, 0));
            }
            b"YMVINFO" => {
                arguments.push(definition(b"LET", 0, 0));
                arguments.extend(
                    [b"NUM".as_slice(), b"SX", b"SY", b"FPS"].map(|field| definition(field, 0, 3)),
                );
            }
            b"YMVEND" => {}
            _ => unreachable!(),
        }
        let variables = Variables {
            variables: [
                (0, vec![2, 8], VariableInitial::Integer(73)),
                (1000, vec![], VariableInitial::Integer(79)),
                (1001, vec![], VariableInitial::Float(83.0)),
                (1002, vec![], VariableInitial::StringExpression(&[])),
            ]
            .into_iter()
            .map(|(slot, dimensions, initial)| Variable {
                scope: VariableScope::Global,
                extension: 0,
                script_id: 1,
                slot,
                dimensions,
                initial,
            })
            .collect(),
        };
        Self {
            version,
            commands: Commands {
                reserved: 0,
                commands: vec![Command { name, arguments }],
                trailing: &[],
            },
            operands,
            variables,
        }
    }

    fn with_program<R>(self, action: impl FnOnce(&Program<'_>) -> R) -> R {
        let mut arguments = Vec::new();
        let mut resources = Vec::<u8>::new();
        for (name, bytes, kind) in &self.operands {
            let id = self.commands.commands[0]
                .arguments
                .iter()
                .position(|argument| argument.name == *name)
                .unwrap();
            arguments.extend((id as u16).to_le_bytes());
            arguments.extend([*kind, 0]);
            arguments.extend((bytes.len() as u32).to_le_bytes());
            arguments.extend((resources.len() as u32).to_le_bytes());
            resources.extend(bytes);
        }
        let mut bytes = b"YSTB".to_vec();
        bytes.extend(self.version.to_le_bytes());
        for word in [1, 4, arguments.len() as u32, resources.len() as u32, 4, 0] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend([0, self.operands.len() as u8, 0, 0]);
        bytes.extend(arguments);
        bytes.extend(resources);
        bytes.extend(1u32.to_le_bytes());
        let scripts = HashMap::from([(1, Script::read(bytes, &self.commands, Some(0)).unwrap())]);
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![],
        };
        action(&Program {
            scripts: &scripts,
            commands: &self.commands,
            labels: &labels,
            variables: &self.variables,
            script_index: None,
        })
    }
}

pub(in crate::vm) fn state<'a>(program: &Program<'a>, version: u32) -> State<'a> {
    State {
        labels: HashMap::new(),
        folded_labels: HashMap::new(),
        declarations: crate::vm::storage::Declarations::new(program.variables, None).unwrap(),
        layout: crate::ybn::registers(version).unwrap(),
        precision: crate::x87::Precision::main_thread(version),
        rules: crate::vm::value::NumericRules::for_version(version),
        texture_backend: version != 500,
        text_files: Default::default(),
        paths: None,
        calendar: None,
        menus: None,
        saves: Default::default(),
        sound: crate::vm::sound::Sound::new(version, true, None).unwrap(),
        movie: crate::vm::movie::MovieRuntime::new(version, Default::default()),
        word_buffer: Default::default(),
        native_text: crate::vm::NativeTextState::for_version(version).unwrap(),
        text_stop: None,
        random: crate::vm::random::Mt19937::new(1),
        shared: Default::default(),
        runtime_variables: matches!(version, 481 | 555)
            .then(crate::vm::storage::RuntimeVariables::default),
        local_defaults: HashMap::new(),
        loop_tokens: Default::default(),
        frame: Default::default(),
        clock_ms: 0,
        presented_at: 0,
        clocks: crate::vm::Clocks::new(version),
        live: None,
        keys: HashMap::new(),
        pending_click: None,
        current: Task {
            name: Bytes::Borrowed(b"SYSTEM"),
            enabled: true,
            active: true,
            priority: 1,
            text_line: 0,
            next_voice: 0,
            source_line: 0,
            position_state: [0; 2],
            rank: 0,
            text_wait: false,
        },
        task_arguments: Default::default(),
        task_visited: false,
        scheduler: Default::default(),
        callers: vec![],
    }
}

fn run<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    host: &mut Recording,
) -> Result<(), Fault> {
    let script = &program.scripts[&1];
    let instruction = &script.instructions()[0];
    execute(
        program,
        state,
        &Operands {
            script,
            id: 1,
            command: &program.commands.commands[0],
            args: script.arguments(instruction),
        },
        host,
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    Info,
    Load(Vec<u8>),
    Frame(i32),
    End,
}

#[derive(Debug, PartialEq, Eq)]
struct Call {
    version: u32,
    target: Option<(Vec<u8>, Option<i64>)>,
    action: Action,
}

struct Recording {
    calls: Vec<Call>,
    info: Option<YmvInfo>,
    fail: Option<Action>,
}

impl Default for Recording {
    fn default() -> Self {
        Self {
            calls: vec![],
            info: Some(INFO),
            fail: None,
        }
    }
}

impl Host for Recording {
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    fn ymv(
        &mut self,
        version: u32,
        target: Option<YmvTarget<'_>>,
        operation: YmvOperation<'_>,
    ) -> io::Result<Option<YmvInfo>> {
        let action = match operation {
            YmvOperation::Info => Action::Info,
            YmvOperation::Load(file) => Action::Load(file.to_vec()),
            YmvOperation::Frame(frame) => Action::Frame(frame),
            YmvOperation::End => Action::End,
        };
        let failed = self.fail.as_ref() == Some(&action);
        self.calls.push(Call {
            version,
            target: target.map(|target| (target.id.to_vec(), target.number)),
            action,
        });
        if failed {
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                "synthetic YMV host failure",
            ))
        } else {
            Ok(self.info)
        }
    }
}

fn id() -> Operand {
    (b"ID", text(b"x"), 3)
}
fn info_operands(version: u32) -> Vec<Operand> {
    if version == 500 { vec![] } else { vec![id()] }
}
fn actions(host: &Recording) -> Vec<Action> {
    host.calls.iter().map(|call| call.action.clone()).collect()
}

#[test]
fn ymv_vm_prechecks_targets_and_loads_before_frame_in_every_layout() {
    for version in VERSIONS {
        let operands = vec![
            (b"FRAME".as_slice(), integer(17), 1),
            id(),
            (b"FILE", text(b"clip"), 3),
        ];
        for fail in [
            None,
            Some(Action::Info),
            Some(Action::Load(b"clip".to_vec())),
        ] {
            Fixture::new(version, b"YMV", operands.clone()).with_program(|program| {
                let mut host = Recording {
                    fail: fail.clone(),
                    ..Recording::default()
                };
                let result = run(program, &mut state(program, version), &mut host);
                let expected = match fail {
                    None => vec![
                        Action::Info,
                        Action::Load(b"clip".to_vec()),
                        Action::Frame(17),
                    ],
                    Some(Action::Info) => vec![Action::Info],
                    _ => vec![Action::Info, Action::Load(b"clip".to_vec())],
                };
                assert_eq!(actions(&host), expected, "{version}");
                assert_eq!(result.is_err(), fail.is_some());
                assert!(
                    host.calls.iter().all(|call| call.version == version
                        && call.target == Some((b"x".to_vec(), None)))
                );
            });
        }
        if version != 500 {
            Fixture::new(version, b"YMV", operands).with_program(|program| {
                let mut host = Recording {
                    info: None,
                    ..Recording::default()
                };
                run(program, &mut state(program, version), &mut host).unwrap();
                assert_eq!(
                    actions(&host),
                    [
                        Action::Info,
                        Action::Load(b"clip".to_vec()),
                        Action::Frame(17),
                    ]
                );
            });
        }
    }
}

#[test]
fn ymv_vm_bare_commands_and_absent_ids_keep_version_specific_lifetimes() {
    for version in VERSIONS {
        // 481 and 555 crash when FILE loads or FRAME is given. The file is
        // read without a target, and FRAME does nothing.
        for (operands, load) in [
            (vec![], false),
            (vec![(b"FRAME".as_slice(), integer(9), 1)], false),
            (vec![(b"FILE".as_slice(), text(b"clip"), 3)], true),
        ] {
            Fixture::new(version, b"YMV", operands).with_program(|program| {
                let mut host = Recording::default();
                run(program, &mut state(program, version), &mut host).unwrap();
                let expected = if load {
                    vec![Action::Load(b"clip".to_vec())]
                } else {
                    vec![]
                };
                assert_eq!(actions(&host), expected);
                assert!(host.calls.iter().all(|call| call.target.is_none()));
            });
        }
        Fixture::new(version, b"YMV", vec![id()]).with_program(|program| {
            let mut host = Recording::default();
            run(program, &mut state(program, version), &mut host).unwrap();
            assert_eq!(actions(&host), [Action::Info]);
        });
        // 481 crashes here; it does nothing, like 555.
        Fixture::new(version, b"YMVEND", vec![]).with_program(|program| {
            let mut host = Recording::default();
            run(program, &mut state(program, version), &mut host).unwrap();
            assert_eq!(
                actions(&host),
                if version == 500 {
                    vec![Action::End]
                } else {
                    vec![]
                }
            );
        });
        // 481 and 555 crash on the null name. No image has no source, so
        // zero is written.
        let mut fixture = Fixture::new(version, b"YMVINFO", vec![]);
        fixture.variables.variables[0].dimensions = vec![];
        fixture.with_program(|program| {
            let mut state = state(program, version);
            let mut host = Recording {
                info: (version == 500).then_some(INFO),
                ..Recording::default()
            };
            run(program, &mut state, &mut host).unwrap();
            assert_eq!(actions(&host), [Action::Info]);
            assert!(host.calls.iter().all(|call| call.target.is_none()));
            let written = program
                .variable_mut(&mut state, 1, 0)
                .unwrap()
                .flat_value(0)
                .clone();
            assert_eq!(
                written,
                Value::Integer(if version == 500 { 73 } else { 0 }),
                "{version}"
            );
        });
    }
    // IDNO alone names the image `.IDNO`.
    for version in [481, 555] {
        Fixture::new(version, b"YMVINFO", vec![(b"IDNO", integer(5), 1)]).with_program(|program| {
            let mut host = Recording::default();
            run(program, &mut state(program, version), &mut host).unwrap();
            assert_eq!(
                host.calls,
                [Call {
                    version,
                    target: Some((vec![], Some(5))),
                    action: Action::Info
                }]
            );
        });
    }
    for version in [481, 555] {
        Fixture::new(
            version,
            b"YMVEND",
            vec![(b"ID", text(b""), 3), (b"IDNO", integer(0), 1)],
        )
        .with_program(|program| {
            let mut host = Recording {
                fail: Some(Action::Info),
                ..Recording::default()
            };
            run(program, &mut state(program, version), &mut host).unwrap();
            assert_eq!(
                host.calls,
                [Call {
                    version,
                    target: Some((vec![], Some(0))),
                    action: Action::End
                }]
            );
        });
    }
}

#[test]
fn ymv_vm_frame_uses_the_low_dword_after_native_float_conversion() {
    let values = [
        (integer(-1), 1, -1),
        (integer(i64::MIN), 1, 0),
        (integer(0x1_0000_0003), 1, 3),
        (integer(i64::MAX), 1, -1),
        (floating(17.875), 2, 17),
        (floating(-19.375), 2, -19),
        (floating(f64::NAN), 2, 0),
        (floating(f64::INFINITY), 2, 0),
        (floating(f64::NEG_INFINITY), 2, 0),
        (floating(9_223_372_036_854_775_808.0), 2, 0),
    ];
    for version in VERSIONS {
        for (bytes, kind, frame) in &values {
            Fixture::new(
                version,
                b"YMV",
                vec![id(), (b"FRAME", bytes.clone(), *kind)],
            )
            .with_program(|program| {
                let mut host = Recording::default();
                run(program, &mut state(program, version), &mut host).unwrap();
                assert_eq!(
                    actions(&host),
                    [Action::Info, Action::Frame(*frame)],
                    "{version}"
                );
            });
        }
    }
}

#[test]
fn ymv_vm_idno_is_nonnegative_and_zero_keeps_its_presence() {
    for version in [481, 555] {
        for (bytes, kind, expected) in [
            (integer(0), 1, Some(0)),
            (integer(i64::MAX), 1, Some(i64::MAX)),
            (floating(7.875), 2, Some(7)),
            (integer(-1), 1, None),
            (floating(f64::NAN), 2, None),
            (floating(f64::INFINITY), 2, None),
        ] {
            Fixture::new(version, b"YMV", vec![id(), (b"IDNO", bytes, kind)]).with_program(
                |program| {
                    let mut host = Recording::default();
                    let result = run(program, &mut state(program, version), &mut host);
                    if let Some(number) = expected {
                        result.unwrap();
                        assert_eq!(host.calls[0].target, Some((b"x".to_vec(), Some(number))));
                    } else {
                        assert!(matches!(result, Err(Fault::Invalid("YMV operand range"))));
                        assert!(host.calls.is_empty());
                    }
                },
            );
        }
        for number in [-1, 0] {
            Fixture::new(version, b"YMV", vec![(b"IDNO", integer(number), 1)]).with_program(
                |program| {
                    let mut host = Recording::default();
                    assert_eq!(
                        run(program, &mut state(program, version), &mut host).is_err(),
                        number < 0
                    );
                    assert!(host.calls.is_empty());
                },
            );
        }
    }
}

#[test]
fn ymv_vm_boolean_flags_use_low_dword_and_queries_use_presence() {
    for version in VERSIONS {
        for (bytes, kind, valid) in [
            (integer(0), 1, true),
            (integer(1), 1, true),
            (integer(0x1_0000_0000), 1, true),
            (integer(-0x1_0000_0000), 1, true),
            (integer(i64::MIN), 1, true),
            (integer(2), 1, false),
            (integer(-1), 1, false),
            (integer(0x1_0000_0002), 1, false),
            (floating(f64::NAN), 2, true),
            (floating(f64::INFINITY), 2, true),
        ] {
            let mut operands = info_operands(version);
            operands.push((b"NUM", bytes, kind));
            Fixture::new(version, b"YMVINFO", operands).with_program(|program| {
                let mut state = state(program, version);
                let mut host = Recording::default();
                let result = run(program, &mut state, &mut host);
                assert_eq!(result.is_ok(), valid, "{version}");
                if valid {
                    assert_eq!(
                        program
                            .variable_mut(&mut state, 1, 0)
                            .unwrap()
                            .flat_value(0),
                        &Value::Integer(i64::from(INFO.frames))
                    );
                } else {
                    assert!(host.calls.is_empty());
                }
            });
        }
    }
}

#[test]
fn ymv_vm_rejects_overwritten_invalid_descriptors_before_any_host_effect() {
    for version in VERSIONS {
        let mut operands = info_operands(version);
        operands.extend([(b"NUM".as_slice(), integer(2), 1), (b"NUM", integer(0), 1)]);
        Fixture::new(version, b"YMVINFO", operands).with_program(|program| {
            let mut host = Recording::default();
            assert!(matches!(
                run(program, &mut state(program, version), &mut host),
                Err(Fault::Invalid("YMV operand range"))
            ));
            assert!(host.calls.is_empty());
        });
    }
    for version in [481, 555] {
        Fixture::new(
            version,
            b"YMV",
            vec![
                (b"FILE", text(b"clip"), 3),
                id(),
                (b"IDNO", integer(-1), 1),
                (b"IDNO", integer(0), 1),
            ],
        )
        .with_program(|program| {
            let mut host = Recording::default();
            assert!(run(program, &mut state(program, version), &mut host).is_err());
            assert!(host.calls.is_empty());
        });
        Fixture::new(
            version,
            b"YMV",
            vec![id(), (b"IDNO", integer(7), 1), (b"IDNO", integer(0), 1)],
        )
        .with_program(|program| {
            let mut host = Recording::default();
            run(program, &mut state(program, version), &mut host).unwrap();
            assert_eq!(host.calls[0].target, Some((b"x".to_vec(), Some(0))));
        });
    }
}

#[test]
fn ymv_vm_info_priority_and_no_selector_are_independent_of_source_presence() {
    for version in VERSIONS {
        for mask in 0..16 {
            for present in [false, true] {
                // 500 always supplies its retained global metadata, even
                // after the encoded source has been released.
                if version == 500 && !present {
                    continue;
                }
                let mut operands = info_operands(version);
                for (index, field) in [b"NUM".as_slice(), b"SX", b"SY", b"FPS"]
                    .into_iter()
                    .enumerate()
                    .rev()
                {
                    if mask & (1 << index) != 0 {
                        operands.push((field, integer(0), 1));
                    }
                }
                Fixture::new(version, b"YMVINFO", operands).with_program(|program| {
                    let mut state = state(program, version);
                    let mut host = Recording {
                        info: present.then_some(INFO),
                        ..Recording::default()
                    };
                    run(program, &mut state, &mut host).unwrap();
                    let expected = if !present {
                        0
                    } else {
                        (0..4)
                            .find(|index| mask & (1 << index) != 0)
                            .map_or(73, |index| {
                                [INFO.frames, INFO.width, INFO.height, INFO.fps][index]
                            })
                    };
                    assert_eq!(
                        program
                            .variable_mut(&mut state, 1, 0)
                            .unwrap()
                            .flat_value(0),
                        &Value::Integer(i64::from(expected)),
                        "{version}/{mask}/{present}"
                    );
                    assert_eq!(actions(&host), [Action::Info]);
                });
            }
        }
    }
}

#[test]
fn ymv_vm_info_sign_extends_each_native_metadata_dword() {
    let info = YmvInfo {
        frames: -1,
        width: i32::MIN,
        height: i32::MAX,
        fps: -17,
    };
    for version in VERSIONS {
        for (field, expected) in [
            (b"NUM".as_slice(), -1),
            (b"SX", i64::from(i32::MIN)),
            (b"SY", i64::from(i32::MAX)),
            (b"FPS", -17),
        ] {
            let mut operands = info_operands(version);
            operands.push((field, integer(0), 1));
            Fixture::new(version, b"YMVINFO", operands).with_program(|program| {
                let mut state = state(program, version);
                let mut host = Recording {
                    info: Some(info),
                    ..Recording::default()
                };
                run(program, &mut state, &mut host).unwrap();
                assert_eq!(
                    program
                        .variable_mut(&mut state, 1, 0)
                        .unwrap()
                        .flat_value(0),
                    &Value::Integer(expected)
                );
            });
        }
    }
}

#[test]
fn ymv_vm_default_result_supports_scalar_array_float_and_missing_slot_zero() {
    for version in VERSIONS {
        for dimensions in [vec![], vec![1], vec![2, 8], vec![0]] {
            for floating in [false, true] {
                let mut operands = info_operands(version);
                operands.push((b"SX", integer(0), 1));
                let mut fixture = Fixture::new(version, b"YMVINFO", operands);
                fixture.variables.variables[0].dimensions = dimensions.clone();
                if floating {
                    fixture.variables.variables[0].initial = VariableInitial::Float(73.0);
                }
                fixture.with_program(|program| {
                    let mut state = state(program, version);
                    let mut host = Recording::default();
                    run(program, &mut state, &mut host).unwrap();
                    let variable = program.variable_mut(&mut state, 1, 0).unwrap();
                    if dimensions == [0] {
                        assert_eq!(variable.flat_len(), 0);
                    } else {
                        assert_eq!(
                            variable.flat_value(0),
                            &if floating {
                                Value::Float(f64::from(INFO.width))
                            } else {
                                Value::Integer(i64::from(INFO.width))
                            }
                        );
                    }
                });
            }
        }
        let mut operands = info_operands(version);
        operands.push((b"NUM", integer(1), 1));
        let mut fixture = Fixture::new(version, b"YMVINFO", operands);
        fixture
            .variables
            .variables
            .retain(|variable| variable.slot != 0);
        fixture.with_program(|program| {
            let mut host = Recording::default();
            run(program, &mut state(program, version), &mut host).unwrap();
            assert_eq!(actions(&host), [Action::Info]);
        });
    }
}

#[test]
fn ymv_vm_explicit_results_write_typed_cells_and_reject_string_results() {
    for version in VERSIONS {
        for (prefix, slot, kind) in [(b'@', 1000, 1), (b'%', 1001, 2), (b'$', 1002, 3)] {
            let mut operands = info_operands(version);
            operands.extend([
                (b"LET".as_slice(), reference(prefix, slot, None), kind),
                (b"FPS", integer(0), 1),
            ]);
            Fixture::new(version, b"YMVINFO", operands).with_program(|program| {
                let mut state = state(program, version);
                let mut host = Recording::default();
                let result = run(program, &mut state, &mut host);
                if kind == 3 {
                    assert!(matches!(result, Err(Fault::Invalid("YMV result type"))));
                } else {
                    result.unwrap();
                    assert_eq!(
                        program
                            .variable_mut(&mut state, 1, slot)
                            .unwrap()
                            .flat_value(0),
                        &if kind == 2 {
                            Value::Float(f64::from(INFO.fps))
                        } else {
                            Value::Integer(i64::from(INFO.fps))
                        }
                    );
                }
                assert_eq!(actions(&host), [Action::Info]);
                assert_eq!(
                    program
                        .variable_mut(&mut state, 1, 0)
                        .unwrap()
                        .flat_value(0),
                    &Value::Integer(73)
                );
            });
        }
        for empty in [false, true] {
            let mut operands = info_operands(version);
            operands.push((b"NUM", integer(0), 1));
            let mut fixture = Fixture::new(version, b"YMVINFO", operands);
            fixture.variables.variables[0].initial = VariableInitial::StringExpression(&[]);
            fixture.variables.variables[0].dimensions = if empty { vec![0] } else { vec![2, 8] };
            fixture.with_program(|program| {
                let mut host = Recording::default();
                let result = run(program, &mut state(program, version), &mut host);
                assert_eq!(result.is_ok(), empty);
            });
        }
        for present in [false, true] {
            if version == 500 && !present {
                continue;
            }
            let mut operands = info_operands(version);
            operands.push((b"LET", reference(b'$', 1002, None), 3));
            Fixture::new(version, b"YMVINFO", operands).with_program(|program| {
                let mut host = Recording {
                    info: present.then_some(INFO),
                    ..Recording::default()
                };
                let result = run(program, &mut state(program, version), &mut host);
                assert_eq!(result.is_ok(), present);
                if !present {
                    assert!(matches!(result, Err(Fault::Invalid("YMV result type"))));
                }
                assert_eq!(actions(&host), [Action::Info]);
            });
        }
    }
}

#[test]
fn ymv_vm_flat_out_of_bounds_precedes_result_type_but_axis_errors_remain() {
    for version in VERSIONS {
        for indices in [
            vec![-1, 0],
            vec![2, 0],
            vec![3, 0],
            vec![i64::MAX, i64::MAX],
        ] {
            for kind in [1, 2, 3] {
                let mut operands = info_operands(version);
                operands.extend([
                    (b"LET".as_slice(), reference(b'@', 0, Some(&indices)), kind),
                    (b"NUM", integer(1), 1),
                ]);
                Fixture::new(version, b"YMVINFO", operands).with_program(|program| {
                    let mut state = state(program, version);
                    let mut host = Recording::default();
                    run(program, &mut state, &mut host).unwrap();
                    assert_eq!(
                        program
                            .variable_mut(&mut state, 1, 0)
                            .unwrap()
                            .flat_value(0),
                        &Value::Integer(73)
                    );
                    assert_eq!(actions(&host), [Action::Info]);
                });
            }
        }
        for indices in [vec![0, 8], vec![1, -1], vec![16]] {
            let mut operands = info_operands(version);
            operands.extend([
                (b"LET".as_slice(), reference(b'@', 0, Some(&indices)), 1),
                (b"NUM", integer(1), 1),
            ]);
            Fixture::new(version, b"YMVINFO", operands).with_program(|program| {
                let mut host = Recording::default();
                let result = run(program, &mut state(program, version), &mut host);
                assert!(matches!(
                    result,
                    Err(Fault::Index { .. })
                        | Err(Fault::Invalid("array rank or scalar reference"))
                ));
                assert_eq!(actions(&host), [Action::Info]);
            });
        }
    }
}

#[test]
fn ymv_vm_bad_let_expression_aborts_before_target_lookup() {
    for version in VERSIONS {
        let mut operands = info_operands(version);
        operands.extend([(b"LET".as_slice(), integer(0), 1), (b"NUM", integer(1), 1)]);
        Fixture::new(version, b"YMVINFO", operands).with_program(|program| {
            let mut host = Recording::default();
            assert!(run(program, &mut state(program, version), &mut host).is_err());
            assert!(host.calls.is_empty());
        });
    }
}

#[test]
fn ymv_vm_host_frame_and_end_failures_are_propagated_without_extra_calls() {
    for version in VERSIONS {
        Fixture::new(version, b"YMV", vec![id(), (b"FRAME", integer(17), 1)]).with_program(
            |program| {
                let mut host = Recording {
                    fail: Some(Action::Frame(17)),
                    ..Recording::default()
                };
                assert!(matches!(
                    run(program, &mut state(program, version), &mut host),
                    Err(Fault::Host(_))
                ));
                assert_eq!(actions(&host), [Action::Info, Action::Frame(17)]);
            },
        );
        Fixture::new(
            version,
            b"YMVEND",
            if version == 500 { vec![] } else { vec![id()] },
        )
        .with_program(|program| {
            let mut host = Recording {
                fail: Some(Action::End),
                ..Recording::default()
            };
            assert!(matches!(
                run(program, &mut state(program, version), &mut host),
                Err(Fault::Host(_))
            ));
            assert_eq!(actions(&host), [Action::End]);
        });
    }
}
