use std::collections::HashMap;
use std::io;

use yuris_core::vm::{Host, LayerOperation, Limits, Program, Site, Stop};
use yuris_core::ybn::{Command, CommandArgument, Commands, Label, Labels, Script, Variables};

fn floating(value: f64) -> Vec<u8> {
    let mut bytes = b"F\x08\0".to_vec();
    bytes.extend(value.to_le_bytes());
    bytes
}

// A second ATAN2 makes the first result's zero sign observable as +/-pi.
fn observe(version: u32, initial: f64, operation: &[u8], a: f64, b: f64) -> i64 {
    let command = |name, names: &[&'static [u8]]| Command {
        name,
        arguments: names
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
            command(b"FLT", &[b"LET", b"SET"]),
            command(
                b"MATH",
                &[b"LET", b"SET", b"SET2", b"SIN", b"POW", b"ATAN2"],
            ),
            command(b"CG", &[b"ID", b"X"]),
            command(b"END", &[]),
        ],
        trailing: &[],
    };
    let variable = b"H\x03\0@\0\x80".to_vec();
    let flag = match operation {
        b"SIN" => 3,
        b"POW" => 4,
        b"ATAN2" => 5,
        _ => unreachable!(),
    };
    let steps = [
        (0, vec![(0, 2, variable.clone()), (1, 2, floating(initial))]),
        (
            1,
            vec![
                (0, 2, variable.clone()),
                (1, 2, floating(a)),
                (2, 2, floating(b)),
                (flag, 1, floating(0.0)),
            ],
        ),
        (
            1,
            vec![
                (0, 2, variable.clone()),
                (1, 2, variable.clone()),
                (2, 2, floating(-1.0)),
                (5, 1, floating(0.0)),
            ],
        ),
        (
            2,
            vec![(0, 3, b"M\x07\0'probe'".to_vec()), (1, 2, variable)],
        ),
        (3, vec![]),
    ];
    let mut code = Vec::new();
    let mut arguments = Vec::new();
    let mut data = Vec::new();
    for (line, (command, fields)) in steps.into_iter().enumerate() {
        code.extend([command, fields.len() as u8]);
        if version < 300 {
            code.extend((line as u32 + 1).to_le_bytes());
        } else {
            code.extend([0, 0]);
        }
        for (id, kind, value) in fields {
            let mut descriptor = (id as u16).to_le_bytes().to_vec();
            descriptor.extend([kind, 0]);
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
            5,
            code.len() as u32,
            arguments.len() as u32,
            data.len() as u32,
            20,
            0,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(code);
        bytes.extend(arguments);
        bytes.extend(data);
        bytes.extend([0; 20]);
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
    let mut capture = Capture::default();
    assert_eq!(
        program.run(&mut capture, Limits::default()).unwrap(),
        Stop::End
    );
    capture.0.unwrap()
}

#[test]
fn math_keeps_negative_zero_in_a_float_variable() {
    for version in [247, 290, 481, 500, 555] {
        for initial in [0.0, -0.0, 1.0] {
            for operation in [b"SIN".as_slice(), b"POW"] {
                assert_eq!(
                    observe(version, initial, operation, -0.0, 1.0),
                    -3,
                    "{version}, {initial:?}, {operation:?}"
                );
            }
        }
    }
}

#[test]
fn math_atan2_uses_the_native_positive_axis_zero() {
    for version in [247, 290, 481, 500, 555] {
        for initial in [0.0, -0.0, 1.0] {
            for (a, b, expected) in [
                (-0.0, 0.0, 3),
                (-0.0, 1.0, 3),
                (-0.0, f64::INFINITY, 3),
                (-1.0, f64::INFINITY, 3),
                (-f64::MIN_POSITIVE, f64::INFINITY, 3),
                (-0.0, -0.0, -1),
                (-0.0, -1.0, -1),
                (-0.0, f64::NEG_INFINITY, -1),
                (0.0, -1.0, 1),
                (-1.0, 1.0, -2),
            ] {
                assert_eq!(
                    observe(version, initial, b"ATAN2", a, b),
                    expected,
                    "{version}, {initial:?}, {a:?}, {b:?}"
                );
            }
        }
    }
}

#[test]
fn math_atan2_keeps_the_unproved_exceptional_input_fallback() {
    // The fallback stores NaN. The integer operand converts it with FISTP.
    let nan_coordinate = i64::MIN;
    for version in [247, 290, 481, 500, 555] {
        for (a, b) in [
            (f64::NAN, f64::INFINITY),
            (-f64::NAN, f64::INFINITY),
            (-0.0, f64::NAN),
            (0.0, -f64::NAN),
        ] {
            assert_eq!(
                observe(version, 1.0, b"ATAN2", a, b),
                nan_coordinate,
                "{version}, {a:?}, {b:?}"
            );
        }
        assert_eq!(
            observe(version, 1.0, b"ATAN2", f64::INFINITY, f64::INFINITY),
            2
        );
        assert_eq!(
            observe(version, 1.0, b"ATAN2", f64::NEG_INFINITY, f64::INFINITY),
            -2
        );
    }
}
