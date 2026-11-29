use super::{Fault, Operands, Program, State, Value, destination_bytes};

fn integer(value: &Value<'_>) -> Result<i64, Fault> {
    match value {
        Value::Float(number)
            if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(number) =>
        {
            Ok(i64::MIN)
        }
        _ => value.int(),
    }
}

pub(super) fn validate<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
    version: u32,
) -> Result<(), Fault> {
    for argument in input.args {
        let definition = input
            .command
            .arguments
            .get(usize::from(argument.id))
            .ok_or(Fault::Invalid("sound argument index"))?;
        if definition.type_code != 0 || definition.name == b"LET" {
            continue;
        }
        // These handlers ignore the assignment tag. Their shared decoder
        // still validates each supplied value, including overwritten fields.
        let value =
            program.evaluate(state, input.id, destination_bytes(input.script, argument)?)?;
        numeric_range(version, definition.flags, integer(&value)?)?;
    }
    Ok(())
}

/// Command argument flags select different native tables in each layout.
fn numeric_range(version: u32, flag: u8, value: i64) -> Result<(), Fault> {
    let (volume, spatial) = match version {
        247 => (9, 11),
        290 | 500 => (11, 13),
        481 | 555 => (12, 14),
        _ => return Err(Fault::Unsupported("sound version")),
    };
    let valid = match flag {
        0 => true,
        1 => value >= 0,
        2 => value >= 1,
        3 => value as u32 <= 1,
        flag if flag == volume => value as u32 <= 256,
        flag if flag == spatial => value as u32 <= 512,
        _ => return Err(Fault::Unsupported("sound argument flag")),
    };
    if valid {
        Ok(())
    } else {
        Err(Fault::Invalid("sound operand range"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::{Effect, Host, Limits, Site, Stop};
    use crate::ybn::{Command, CommandArgument, Commands, Label, Labels, Script, Variables};
    use std::collections::HashMap;
    use std::io;

    fn guard_program(
        version: u32,
        flag: u8,
        values: &[i64],
    ) -> (Result<Stop, super::super::Error>, usize) {
        let commands = Commands {
            reserved: 0,
            commands: vec![
                Command {
                    name: b"SOUND",
                    arguments: vec![
                        CommandArgument {
                            name: b"ID",
                            type_code: 1,
                            flags: 0,
                        },
                        CommandArgument {
                            name: b"VOLUME",
                            type_code: 0,
                            flags: flag,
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
        let mut data = b"M\x06\0\"leaf\"".to_vec();
        let mut descriptors = vec![(0u16, 3u8, 0u8, data.len() as u32, 0u32)];
        for &value in values {
            let offset = data.len() as u32;
            data.extend(b"L\x08\0");
            data.extend(value.to_le_bytes());
            // Native SOUND ignores this compound-assignment tag.
            descriptors.push((1, 1, 7, 11, offset));
        }
        let count = descriptors.len() as u8;
        let mut argument_bytes = Vec::new();
        for (id, kind, assignment, size, offset) in descriptors {
            argument_bytes.extend(id.to_le_bytes());
            argument_bytes.extend([kind, assignment]);
            argument_bytes.extend(size.to_le_bytes());
            argument_bytes.extend(offset.to_le_bytes());
        }
        let mut bytes = b"YSTB".to_vec();
        bytes.extend(version.to_le_bytes());
        if version <= 290 {
            let length = 12 + argument_bytes.len() as u32;
            for word in [length, data.len() as u32, 32 + length, 0, 0, 0] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend([0, count, 1, 0, 0, 0]);
            bytes.extend(argument_bytes);
            bytes.extend([1, 0, 2, 0, 0, 0]);
            bytes.extend(data);
        } else {
            for word in [2, 8, argument_bytes.len() as u32, data.len() as u32, 8, 0] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend([0, count, 0, 0, 1, 0, 0, 0]);
            bytes.extend(argument_bytes);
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
        struct Effects(usize);
        impl Host for Effects {
            fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
                Ok(())
            }
            fn effect(
                &mut self,
                _: &Command<'_>,
                _: &Script,
                _: &[crate::ybn::Argument],
            ) -> Effect {
                self.0 += 1;
                Effect::Ignore
            }
        }
        let mut host = Effects::default();
        let result = program.run(&mut host, Limits::default());
        (result, host.0)
    }

    #[test]
    fn sound_validation_precedes_host_effects_and_checks_overwritten_operands() {
        for (version, flag) in [(247, 9), (290, 11), (481, 12), (500, 11), (555, 12)] {
            for values in [&[73][..], &[(1_i64 << 32) + 73]] {
                assert_eq!(guard_program(version, flag, values).0.unwrap(), Stop::End);
            }
            for values in [&[257][..], &[(1_i64 << 32) + 257], &[257, 73]] {
                let (result, effects) = guard_program(version, flag, values);
                assert!(matches!(
                    result.unwrap_err().fault,
                    Fault::Invalid("sound operand range")
                ));
                assert_eq!(effects, 0);
            }
        }
    }

    #[test]
    fn sound_float_operands_use_native_truncation_and_integer_indefinite() {
        for (value, expected) in [
            (17.875, 17),
            (-19.375, -19),
            (f64::NAN, i64::MIN),
            (f64::INFINITY, i64::MIN),
            (f64::NEG_INFINITY, i64::MIN),
            (9_223_372_036_854_775_808.0, i64::MIN),
            (-9_223_372_036_854_775_808.0, i64::MIN),
        ] {
            assert_eq!(integer(&Value::Float(value)).unwrap(), expected);
        }
        assert_eq!(
            integer(&Value::Integer(0x1_0000_0017)).unwrap(),
            0x1_0000_0017
        );
        assert!(integer(&Value::EMPTY).is_err());
    }

    #[test]
    fn sound_operand_ranges_use_each_versions_flag_table() {
        for (version, volume, spatial) in [
            (247, 9, 11),
            (290, 11, 13),
            (481, 12, 14),
            (500, 11, 13),
            (555, 12, 14),
        ] {
            for (flag, maximum) in [(3, 1), (volume, 256), (spatial, 512)] {
                for value in [0, 1, maximum, (1_i64 << 32) + maximum, i64::MIN] {
                    assert!(
                        numeric_range(version, flag, value).is_ok(),
                        "{version}/{flag}/{value}"
                    );
                }
                for value in [-1, maximum + 1, (1_i64 << 32) + maximum + 1] {
                    assert!(
                        numeric_range(version, flag, value).is_err(),
                        "{version}/{flag}/{value}"
                    );
                }
            }
            for value in [0, 17, i64::MAX] {
                assert!(numeric_range(version, 1, value).is_ok());
            }
            for value in [-1, i64::MIN] {
                assert!(numeric_range(version, 1, value).is_err());
            }
            for value in [1, 17, i64::MAX] {
                assert!(numeric_range(version, 2, value).is_ok());
            }
            for value in [0, -1, i64::MIN] {
                assert!(numeric_range(version, 2, value).is_err());
            }
            for value in [i64::MIN, -19, 0, i64::MAX] {
                assert!(numeric_range(version, 0, value).is_ok());
            }
        }
    }
}
