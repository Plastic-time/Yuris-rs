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
    let commands = Commands {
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
    let mut data = b"M\x03\0'x'".to_vec();
    let expression_offset = data.len() as u32;
    let expression_length = expression.len() as u32;
    data.extend(expression);
    let mut arguments = Vec::new();
    for (id, kind, size, offset) in [
        (0u16, 3, expression_offset, 0),
        (1, kind, expression_length, expression_offset),
    ] {
        arguments.extend(id.to_le_bytes());
        arguments.extend([kind, 0]);
        arguments.extend(size.to_le_bytes());
        arguments.extend(offset.to_le_bytes());
    }
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(version.to_le_bytes());
    if version < 300 {
        let code_size = 12 + arguments.len() as u32;
        for word in [code_size, data.len() as u32, 32 + code_size, 0, 0, 0] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend([0, 2, 1, 0, 0, 0]);
        bytes.extend(arguments);
        bytes.extend([1, 0, 2, 0, 0, 0]);
        bytes.extend(data);
    } else {
        for word in [2, 8, arguments.len() as u32, data.len() as u32, 8, 0] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend([0, 2, 0, 0, 1, 0, 0, 0]);
        bytes.extend(arguments);
        bytes.extend(data);
        bytes.extend([1u32, 2].into_iter().flat_map(u32::to_le_bytes));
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
