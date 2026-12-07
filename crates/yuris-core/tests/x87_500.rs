use std::collections::HashMap;
use std::io;

use yuris_core::vm::{Host, LayerOperation, Limits, Program, Site, Stop};
use yuris_core::ybn::{Command, CommandArgument, Commands, Label, Labels, Script, Variables};

fn floating(value: f64) -> Vec<u8> {
    let mut bytes = b"F\x08\0".to_vec();
    bytes.extend(value.to_le_bytes());
    bytes
}

fn binary(a: f64, op: u8, b: f64) -> Vec<u8> {
    let mut bytes = floating(a);
    bytes.extend(floating(b));
    bytes.extend([op, 0, 0]);
    bytes
}

fn coordinate(version: u32, expression: Vec<u8>) -> i64 {
    coordinate_kind(version, 2, expression)
}

fn coordinate_kind(version: u32, kind: u8, expression: Vec<u8>) -> i64 {
    coordinate_after(version, kind, expression, None)
}

fn coordinate_after(
    version: u32,
    kind: u8,
    expression: Vec<u8>,
    math: Option<(&'static [u8], f64, f64)>,
) -> i64 {
    let mut commands = Commands {
        reserved: 0,
        commands: vec![
            Command {
                name: b"CG",
                arguments: vec![
                    CommandArgument {
                        name: b"ID",
                        type_code: 1,
                        flags: 0,
                    },
                    CommandArgument {
                        name: b"X",
                        type_code: 0,
                        flags: 0,
                    },
                ],
            },
            Command {
                name: b"END",
                arguments: vec![],
            },
        ],
        trailing: &[],
    };
    let mut steps = Vec::new();
    let mut assignment = 0;
    let variable = b"H\x03\0@\0\x80".to_vec();
    if let Some((operation, lhs, rhs)) = math {
        assignment = match operation {
            b"+=" => 1,
            b"-=" => 2,
            b"*=" => 3,
            b"INT*=" => 3,
            b"/=" | b"INT/=" => 4,
            b"%=" | b"INT%=" => 5,
            _ => 0,
        };
        commands.commands.push(Command {
            name: if operation.starts_with(b"INT") {
                b"INT"
            } else {
                b"FLT"
            },
            arguments: [b"LET".as_slice(), b"SET"]
                .map(|name| CommandArgument {
                    name,
                    type_code: 0,
                    flags: 0,
                })
                .into_iter()
                .collect(),
        });
        commands.commands.push(Command {
            name: if assignment == 0 { b"MATH" } else { b"LET" },
            arguments: if assignment == 0 {
                vec![b"LET".as_slice(), b"SET", b"SET2", operation]
            } else {
                vec![b"LET".as_slice(), b"SET"]
            }
            .into_iter()
            .map(|name| CommandArgument {
                name,
                type_code: 0,
                flags: 0,
            })
            .collect(),
        });
        steps.push((
            2,
            vec![
                (0, 2, variable.clone()),
                (
                    1,
                    2,
                    floating(if assignment == 0 && operation != b"INT" {
                        0.0
                    } else {
                        lhs
                    }),
                ),
            ],
        ));
        let mut fields = vec![
            (0, 2, variable),
            if matches!(operation, b"INT/=" | b"INT%=") {
                // An integer literal in an integer-mode operand.
                let mut bytes = b"L\x08\0".to_vec();
                bytes.extend((rhs as i64).to_le_bytes());
                (1, 1, bytes)
            } else {
                (1, 2, floating(if assignment == 0 { lhs } else { rhs }))
            },
        ];
        if assignment == 0 {
            fields.extend([(2, 2, floating(rhs)), (3, 1, floating(0.0))]);
        }
        if operation != b"INT" {
            steps.push((3, fields));
        }
    }
    steps.push((
        0,
        vec![(0, 3, b"M\x03\0'x'".to_vec()), (1, kind, expression)],
    ));
    steps.push((1, vec![]));
    let instruction_count = steps.len() as u32;
    let mut data = Vec::new();
    let mut arguments = Vec::new();
    let mut code = Vec::new();
    for (line, (command, fields)) in steps.into_iter().enumerate() {
        code.extend([command, fields.len() as u8]);
        if version < 300 {
            code.extend((line as u32 + 1).to_le_bytes());
        } else {
            code.extend([0, 0]);
        }
        for (id, value_type, value) in fields {
            let mut descriptor = (id as u16).to_le_bytes().to_vec();
            descriptor.extend([
                value_type,
                if command == 3 && id == 0 {
                    assignment
                } else {
                    0
                },
            ]);
            descriptor.extend((value.len() as u32).to_le_bytes());
            descriptor.extend((data.len() as u32).to_le_bytes());
            if version < 300 {
                code.extend(descriptor);
            } else {
                arguments.extend(descriptor);
            }
            data.extend(value);
        }
    }
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(version.to_le_bytes());
    if version < 300 {
        for word in [
            code.len() as u32,
            data.len() as u32,
            32 + code.len() as u32,
            0,
            0,
            0,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(code);
        bytes.extend(data);
    } else {
        for word in [
            instruction_count,
            code.len() as u32,
            arguments.len() as u32,
            data.len() as u32,
            4 * instruction_count,
            0,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(code);
        bytes.extend(arguments);
        bytes.extend(data);
        for line in 1..=instruction_count {
            bytes.extend(line.to_le_bytes());
        }
    }
    let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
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
    let variables = Variables { variables: vec![] };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    #[derive(Default)]
    struct Capture(Option<i64>);
    impl Host for Capture {
        fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
            Ok(())
        }
        fn layer(
            &mut self,
            _: &[u8],
            _: i64,
            operation: LayerOperation<'_>,
        ) -> io::Result<Option<i64>> {
            if let LayerOperation::Change(change) = operation {
                self.0 = change.x;
            }
            Ok(None)
        }
    }
    let mut host = Capture::default();
    assert_eq!(
        program.run(&mut host, Limits::default()).unwrap(),
        Stop::End
    );
    host.0.unwrap()
}

#[test]
fn version_500_rounds_an_expression_before_integer_conversion() {
    for (op, rhs) in [(b'+', 0.0), (b'-', 0.0), (b'*', 1.0), (b'/', 1.0)] {
        assert_eq!(
            coordinate(500, binary(959.999_999_7, op, rhs)),
            960,
            "{}",
            char::from(op)
        );
    }
}

#[test]
fn version_500_keeps_the_sticky_bit_before_a_24_bit_tie() {
    let mut expression = binary(1.0 + 2f64.powi(-24), b'+', 2f64.powi(-54));
    expression.extend(floating(1.0));
    expression.extend(b"-\0\0");
    expression.extend(floating(8_388_608.0));
    expression.extend(b"*\0\0");
    assert_eq!(coordinate(500, expression), 1);
}

#[test]
fn the_other_versions_keep_their_existing_expression_precision() {
    for version in [247, 290, 481, 555] {
        assert_eq!(
            coordinate(version, binary(959.999_999_7, b'+', 0.0)),
            959,
            "{version}"
        );
    }
}

#[test]
fn version_500_uses_the_descriptor_mode_for_the_whole_expression() {
    assert_eq!(coordinate_kind(500, 1, binary(0.9, b'+', 0.9)), 0);
    let mut expression = b"L\x08\0".to_vec();
    expression.extend(5i64.to_le_bytes());
    expression.extend(b"L\x08\0");
    expression.extend(2i64.to_le_bytes());
    expression.extend(b"/\0\0");
    expression.extend(floating(0.5));
    expression.extend(b"+\0\0");
    assert_eq!(coordinate(500, expression), 3);
}

#[test]
fn version_500_math_uses_the_native_precision_at_its_dispatch() {
    let reference = b"H\x03\0@\0\x80".to_vec();
    for (operation, a, b) in [
        (b"SQRT".as_slice(), 921599.999424, 0.0),
        (b"POW", 959.9999997, 1.0),
    ] {
        assert_eq!(
            coordinate_after(500, 2, reference.clone(), Some((operation, a, b))),
            960
        );
        for version in [247, 290, 481, 555] {
            assert_eq!(
                coordinate_after(version, 2, reference.clone(), Some((operation, a, b))),
                959
            );
        }
    }
}

#[test]
fn compound_float_assignments_use_main_thread_precision() {
    let variable = b"H\x03\0@\0\x80".to_vec();
    for (op, rhs) in [
        (b"+=".as_slice(), 0.0),
        (b"-=", 0.0),
        (b"*=", 1.0),
        (b"/=", 1.0),
    ] {
        assert_eq!(
            coordinate_after(500, 2, variable.clone(), Some((op, 959.9999997, rhs))),
            960
        );
        for version in [247, 290, 481, 555] {
            assert_eq!(
                coordinate_after(version, 2, variable.clone(), Some((op, 959.9999997, rhs))),
                959
            );
        }
    }
}

#[test]
fn compound_division_and_remainder_keep_the_destination_for_a_zero_divisor() {
    let variable = b"H\x03\0@\0\x80".to_vec();
    for version in [247, 290, 481, 500, 555] {
        for (op, lhs, rhs, kind, expected) in [
            (b"/=".as_slice(), 5.5, 0.0, 2, 5),
            (b"/=", 5.5, -0.0, 2, 5),
            (b"/=", 5.5, f64::NAN, 2, 5),
            (b"INT/=", 7.0, 0.0, 1, 7),
            (b"INT%=", 7.0, 0.0, 1, 7),
            (b"INT/=", -7.0, 2.0, 1, -3),
            (b"INT%=", -7.0, 2.0, 1, -1),
        ] {
            assert_eq!(
                coordinate_after(version, kind, variable.clone(), Some((op, lhs, rhs))),
                expected,
                "{version}: {lhs} {} {rhs}",
                String::from_utf8_lossy(op)
            );
        }
    }
}

#[test]
fn system_pi_reads_through_its_float_record_on_both_stacks() {
    // ysv.ybn declares slot 10 as FLT, so the integer stack also calls the
    // float getter and truncates PI.
    for version in [247, 290, 481, 500, 555] {
        for kind in [1, 2, 3] {
            assert_eq!(
                coordinate_kind(version, kind, b"H\x03\0@\x0a\0".to_vec()),
                3,
                "{version} {kind}"
            );
        }
    }
}

#[test]
fn float_results_use_fistp_at_integer_consumers() {
    let mut expression = b"L\x08\0".to_vec();
    expression.extend((1i64 << 62).to_le_bytes());
    expression.extend(b"L\x08\0");
    expression.extend(2i64.to_le_bytes());
    expression.extend(b"*\0\0");
    for version in [247, 290, 481, 500, 555] {
        assert_eq!(
            coordinate(version, expression.clone()),
            i64::MIN,
            "{version}"
        );
        for number in [f64::NAN, f64::INFINITY, -f64::INFINITY, 2f64.powi(63)] {
            assert_eq!(coordinate(version, floating(number)), i64::MIN, "{version}");
        }
    }
}

#[test]
fn integer_declarations_and_writes_use_fistp() {
    let reference = b"H\x03\0@\0\x80".to_vec();
    for (operation, lhs, rhs) in [
        (b"INT".as_slice(), 2f64.powi(63), 0.0),
        (b"INT*=", 2f64.powi(62), 2.0),
    ] {
        for version in [247, 290, 481, 500, 555] {
            assert_eq!(
                coordinate_after(version, 1, reference.clone(), Some((operation, lhs, rhs))),
                i64::MIN,
                "{version}"
            );
        }
    }
}

#[test]
fn compound_float_remainder_truncates_both_operands_in_every_version() {
    let mut twice = b"H\x03\0@\0\x80".to_vec();
    twice.extend(floating(2.0));
    twice.extend(b"*\0\0");
    for version in [247, 290, 481, 500, 555] {
        for (lhs, rhs, expected) in [
            (5.5, 2.0, 2),
            (-5.5, 2.0, -2),
            (7.75, 3.9, 2),
            (5.5, 0.0, 11),
            (5.5, f64::NAN, 11),
            // The engine crashes when the divisor converts to 0.
            (5.5, 0.5, 11),
            (2f64.powi(63), 2.0, 0),
            (5.5, 2f64.powi(63), 10),
        ] {
            assert_eq!(
                coordinate_after(version, 2, twice.clone(), Some((b"%=", lhs, rhs))),
                expected,
                "{version}: {lhs} %= {rhs}"
            );
        }
    }
}

#[test]
fn floating_division_by_zero_or_nan_returns_zero_in_every_version() {
    for version in [247, 290, 481, 500, 555] {
        for divisor in [0.0, -0.0, f64::NAN] {
            // Adding 1 tells a zero result from NaN, which converts to 0
            // outside 500.
            let mut expression = binary(5.5, b'/', divisor);
            expression.extend(floating(1.0));
            expression.extend(b"+\0\0");
            assert_eq!(
                coordinate(version, expression),
                1,
                "{version}: 5.5 / {divisor}"
            );
        }
    }
}

#[test]
fn floating_remainder_discards_the_right_operand_in_every_version() {
    for version in [247, 290, 481, 500, 555] {
        assert_eq!(coordinate(version, binary(5.5, b'%', 2.0)), 5, "{version}");
    }
}

#[test]
fn non_500_integer_mode_does_not_receive_the_float_remainder_correction() {
    for version in [247, 290, 481, 555] {
        assert_eq!(coordinate_kind(version, 1, binary(5.5, b'%', 2.0)), 1);
    }
}
