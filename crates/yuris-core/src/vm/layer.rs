use super::native::Operands;
use super::value::{Bytes, Value};
use super::{Fault, Host, Program, State, VisualResult, destination_bytes};

mod cgact;
pub use cgact::{CgActPlan, cgact_field, cgact_operations};

/// The part of a graphical layer that headless scripts can query.
#[derive(Default)]
pub struct LayerChange {
    pub create: bool,
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub enabled: Option<i64>,
}

pub enum LayerOperation<'a> {
    Change(LayerChange),
    Swap {
        destination: &'a [u8],
        restore_presentation: bool,
    },
    Remove,
    Query(&'a [u8]),
}

/// Evaluated operands for a native graphics or text-setting command.
pub struct VisualCommand<'a> {
    pub name: &'a [u8],
    pub operands: Vec<VisualOperand<'a>>,
}

pub struct VisualOperand<'a> {
    pub name: &'a [u8],
    pub assignment: u8,
    value: Option<Value<'a>>,
}

impl<'a> VisualOperand<'a> {
    pub fn new(name: &'a [u8], value: VisualResult) -> Self {
        Self {
            name,
            assignment: 0,
            value: match value {
                VisualResult::Unchanged => None,
                VisualResult::Integer(value) => Some(Value::Integer(value)),
                VisualResult::Text(bytes) => Some(Value::String(Bytes::Owned(bytes.into()))),
                VisualResult::DialogInput { .. } => None,
            },
        }
    }

    pub fn integer(&self) -> Option<i64> {
        self.value.as_ref()?.int().ok()
    }

    pub fn text(&self) -> Option<&[u8]> {
        match self.value.as_ref()? {
            Value::String(bytes) => Some(bytes.get()),
            _ => None,
        }
    }
}

impl<'a> VisualCommand<'a> {
    pub fn operand(&self, name: &[u8]) -> Option<&VisualOperand<'a>> {
        self.operands.iter().find(|operand| operand.name == name)
    }
}

pub(super) fn visual<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
) -> Result<VisualCommand<'a>, Fault> {
    let mut operands = Vec::new();
    operands
        .try_reserve_exact(input.args.len())
        .map_err(Fault::Allocation)?;
    for arg in input.args {
        let definition = input.command.arguments.get(usize::from(arg.id));
        let name = definition.map_or(b"".as_slice(), |definition| definition.name);
        // LET is written by the VM. An operand with no expression can still
        // be reported by the renderer, together with its keyword and site.
        let mut value = if matches!(name, b"LET" | b"LETSTR") {
            None
        } else if let Ok(bytes) = destination_bytes(input.script, arg) {
            Some(program.evaluate(state, input.id, bytes)?)
        } else {
            None
        };
        let boolean = input.command.name == b"CGACT"
            && cgact_field(input.script.header.version, name)
            && definition.is_some_and(|definition| definition.flags == 3);
        if layer_command(input.command.name) && layer_number(name) || boolean {
            if let (Some(definition), Some(value)) = (definition, value.as_mut()) {
                let integer = layer_integer(value)?;
                if boolean {
                    if integer as u32 > 1 {
                        return Err(Fault::Invalid("CGACT boolean operand range"));
                    }
                } else {
                    check_layer_number(definition.flags, integer)?;
                }
                *value = Value::Integer(if boolean {
                    i64::from(integer as u32)
                } else {
                    integer
                });
            }
            operands.retain(|operand: &VisualOperand<'_>| operand.name != name);
        }
        operands.push(VisualOperand {
            name,
            assignment: arg.assignment,
            value,
        });
    }
    Ok(VisualCommand {
        name: input.command.name,
        operands,
    })
}

pub(super) fn graphics<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<bool, Fault> {
    for arg in input.args {
        if let Some(definition) = input.command.arguments.get(usize::from(arg.id))
            && layer_number(definition.name)
        {
            let value = program.evaluate(state, input.id, destination_bytes(input.script, arg)?)?;
            let integer = layer_integer(&value)?;
            check_layer_number(definition.flags, integer)?;
        }
    }
    if input.argument(b"ID").is_none() {
        return Ok(false);
    }
    let field = if matches!(input.script.header.version, 481 | 555) {
        b"IDNO".as_slice()
    } else if input.script.header.version == 500 {
        b"".as_slice()
    } else {
        b"NO".as_slice()
    };
    let resolved = resolved_name(program, state, input, b"ID", field)?;
    let query = |name: &[u8]| input.argument(name).is_some();
    let operations = if input.command.name == b"CGACT" {
        cgact_operations(input.script.header.version, query)
    } else {
        CgActPlan::default()
    };
    if input.command.name == b"CGACT" && matches!(operations.terminal, Some(b"SWAP" | b"SWAP2")) {
        let legacy = matches!(input.script.header.version, 247 | 290);
        if !query(b"ID2") && !(legacy && query(b"NO2")) {
            return Err(Fault::Invalid("CGACT SWAP requires ID2"));
        }
        let field = if legacy {
            b"NO2".as_slice()
        } else {
            b"IDNO2".as_slice()
        };
        let destination = resolved_name(program, state, input, b"ID2", field)?;
        host.layer(
            &resolved,
            0,
            LayerOperation::Swap {
                destination: &destination,
                restore_presentation: operations.terminal == Some(b"SWAP2"),
            },
        )
        .map_err(Fault::Host)?;
        return Ok(true);
    }
    let operand = |name: &[u8]| -> Result<Option<i64>, Fault> {
        if input.argument(name).is_some_and(|arg| arg.assignment == 0) {
            return Ok(Some(input.int(program, state, name, 0)?));
        }
        Ok(None)
    };
    let update = match input.command.name {
        b"CG" => LayerOperation::Change(LayerChange {
            create: query(b"FILE") || query(b"SX") || query(b"SY"),
            x: operand(b"X")?,
            y: operand(b"Y")?,
            width: operand(b"SX")?,
            height: operand(b"SY")?,
            enabled: operand(b"E")?,
        }),
        b"CGACT" => LayerOperation::Change(LayerChange {
            create: matches!(
                operations.terminal,
                Some(b"SIZE" | b"SIZE2" | b"SIZE3" | b"SIZE4" | b"SIZE5" | b"COPY" | b"COPY2")
            ) || operations.prefix().any(|op| op == b"TEXT"),
            width: if matches!(
                operations.terminal,
                Some(b"SIZE" | b"SIZE2" | b"SIZE3" | b"SIZE4" | b"SIZE5")
            ) {
                operand(b"SX")?
            } else {
                None
            },
            height: if matches!(
                operations.terminal,
                Some(b"SIZE" | b"SIZE2" | b"SIZE3" | b"SIZE4" | b"SIZE5")
            ) {
                operand(b"SY")?
            } else {
                None
            },
            ..LayerChange::default()
        }),
        b"CGEND" => LayerOperation::Remove,
        b"CGINFO" => {
            let base = [b"EXIST".as_slice(), b"X", b"Y", b"SX", b"SY", b"E"];
            let Some(field) = base.into_iter().find(|name| query(name)).or_else(|| {
                if !host.draws() {
                    return None;
                }
                [b"A".as_slice(), b"Z", b"LINT", b"LINT2"]
                    .into_iter()
                    .find(|name| query(name))
            }) else {
                return Ok(false);
            };
            LayerOperation::Query(field)
        }
        _ => return Ok(false),
    };
    let result = host.layer(&resolved, 0, update).map_err(Fault::Host)?;
    if input.command.name == b"CGINFO" {
        let Some(result) = result else {
            return Ok(false);
        };
        input.let_value(program, state, Value::Integer(result))?;
    }
    Ok(true)
}

fn resolved_name<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
    id_field: &[u8],
    number_field: &[u8],
) -> Result<Vec<u8>, Fault> {
    let id = input
        .argument(id_field)
        .map(|_| input.value(program, state, id_field)?.string())
        .transpose()?;
    let id = id.as_ref().map_or(b"".as_slice(), Bytes::get);
    let number = input
        .args
        .iter()
        .rev()
        .find(|arg| {
            input
                .command
                .arguments
                .get(usize::from(arg.id))
                .is_some_and(|definition| definition.name == number_field)
        })
        .map(|arg| {
            layer_integer(&program.evaluate(
                state,
                input.id,
                destination_bytes(input.script, arg)?,
            )?)
        })
        .transpose()?;
    let mut resolved = Vec::new();
    resolved.try_reserve(id.len()).map_err(Fault::Allocation)?;
    resolved.extend_from_slice(id);
    if let Some(number) = number {
        let suffix = format!(".{number}");
        resolved
            .try_reserve(suffix.len())
            .map_err(Fault::Allocation)?;
        resolved.extend_from_slice(suffix.as_bytes());
    }
    Ok(resolved)
}

fn layer_command(name: &[u8]) -> bool {
    matches!(name, b"CG" | b"CGACT" | b"CGEND" | b"CGINFO")
}

fn layer_number(name: &[u8]) -> bool {
    matches!(
        name,
        b"NO"
            | b"NO2"
            | b"NO3"
            | b"NO4"
            | b"IDNO"
            | b"IDNO2"
            | b"IDNO3"
            | b"IDNO4"
            | b"TNO"
            | b"TIDNO"
    )
}

fn check_layer_number(flag: u8, value: i64) -> Result<(), Fault> {
    if match flag {
        1 => value >= 0,
        2 => value >= 1,
        _ => true,
    } {
        Ok(())
    } else {
        Err(Fault::Invalid("graphics layer number range"))
    }
}

fn layer_integer(value: &Value<'_>) -> Result<i64, Fault> {
    match value {
        Value::Float(number)
            if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(number) =>
        {
            Ok(i64::MIN)
        }
        _ => value.int(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::{Limits, Site, Stop};
    use crate::ybn::{Command, CommandArgument, Commands, Label, Labels, Script, Variables};
    use std::{collections::HashMap, io};

    type NumberedRun = (Result<Stop, crate::vm::Error>, Vec<(Vec<u8>, i64)>, usize);

    fn numbered_command(
        version: u32,
        command_name: &'static [u8],
        field: &'static [u8],
        flag: u8,
        values: &[i64],
        draws: bool,
    ) -> NumberedRun {
        numbered_bits(version, command_name, field, flag, values, draws, 1)
    }

    fn numbered_bits(
        version: u32,
        command_name: &'static [u8],
        field: &'static [u8],
        flag: u8,
        values: &[i64],
        draws: bool,
        kind: u8,
    ) -> NumberedRun {
        let commands = Commands {
            reserved: 0,
            commands: vec![
                Command {
                    name: command_name,
                    arguments: vec![
                        CommandArgument {
                            name: b"ID",
                            type_code: 1,
                            flags: 0,
                        },
                        CommandArgument {
                            name: field,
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
        let mut data = b"M\x03\0\"x\"".to_vec();
        let mut descriptors = vec![(0u16, 3u8, 0u8, data.len() as u32, 0u32)];
        for &value in values {
            let offset = data.len() as u32;
            data.extend(if kind == 2 { b"F\x08\0" } else { b"L\x08\0" });
            data.extend(value.to_le_bytes());
            descriptors.push((1, kind, 0, 11, offset));
        }
        let count = descriptors.len() as u8;
        let mut arguments = Vec::new();
        for (id, kind, assignment, size, offset) in descriptors {
            arguments.extend(id.to_le_bytes());
            arguments.extend([kind, assignment]);
            arguments.extend(size.to_le_bytes());
            arguments.extend(offset.to_le_bytes());
        }
        let mut bytes = b"YSTB".to_vec();
        bytes.extend(version.to_le_bytes());
        if version <= 290 {
            let length = 12 + arguments.len() as u32;
            for word in [length, data.len() as u32, 32 + length, 0, 0, 0] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend([0, count, 1, 0, 0, 0]);
            bytes.extend(arguments);
            bytes.extend([1, 0, 2, 0, 0, 0]);
            bytes.extend(data);
        } else {
            for word in [2, 8, arguments.len() as u32, data.len() as u32, 8, 0] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend([0, count, 0, 0, 1, 0, 0, 0]);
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
        struct Capture {
            draws: bool,
            keys: Vec<(Vec<u8>, i64)>,
            effects: usize,
        }
        impl Host for Capture {
            fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
                Ok(())
            }
            fn draws(&self) -> bool {
                self.draws
            }
            fn visual(&mut self, _: Site, _: VisualCommand<'_>) -> io::Result<()> {
                self.effects += 1;
                Ok(())
            }
            fn layer(
                &mut self,
                id: &[u8],
                number: i64,
                _: LayerOperation<'_>,
            ) -> io::Result<Option<i64>> {
                self.keys.push((id.to_vec(), number));
                Ok(None)
            }
        }
        let mut host = Capture {
            draws,
            keys: vec![],
            effects: 0,
        };
        let result = program.run(&mut host, Limits::default());
        (result, host.keys, host.effects)
    }

    #[test]
    fn layer_numbers_vm_preserve_zero_in_headless_names() {
        for version in [481, 555] {
            let (result, keys, _) = numbered_command(version, b"CG", b"IDNO", 1, &[0], false);
            assert_eq!(result.unwrap(), Stop::End);
            assert_eq!(keys, [(b"x.0".to_vec(), 0)]);
            let (_, keys, _) = numbered_command(version, b"CG", b"IDNO", 1, &[1, 0], false);
            assert_eq!(keys, [(b"x.0".to_vec(), 0)]);
            let (_, keys, _) = numbered_command(version, b"CG", b"IDNO", 1, &[], false);
            assert_eq!(keys, [(b"x".to_vec(), 0)]);
        }
    }

    #[test]
    fn layer_numbers_vm_check_every_descriptor_before_host_calls() {
        for draws in [false, true] {
            for (version, command, field, flag, values) in [
                (247, b"CG".as_slice(), b"NO".as_slice(), 2, &[0][..]),
                (290, b"CGEND", b"NO", 2, &[0]),
                (290, b"CG", b"TNO", 2, &[0]),
                (481, b"CGACT", b"IDNO2", 1, &[-1]),
                (555, b"CGACT", b"IDNO3", 1, &[-1, 0]),
            ] {
                let (result, keys, effects) =
                    numbered_command(version, command, field, flag, values, draws);
                assert!(result.is_err(), "{version} {field:?} {values:?}");
                assert!(keys.is_empty());
                assert_eq!(effects, 0);
            }
        }
        for (version, field, flag, value) in
            [(290, b"NO3".as_slice(), 0, 0), (555, b"TIDNO", 0, i64::MIN)]
        {
            let (result, _, _) = numbered_command(version, b"CGACT", field, flag, &[value], false);
            assert_eq!(result.unwrap(), Stop::End);
        }
    }

    #[test]
    fn layer_numbers_vm_reject_indefinite_float_conversion_before_host_calls() {
        for draws in [false, true] {
            for (version, field, flag) in [
                (247, b"NO".as_slice(), 2),
                (290, b"NO", 2),
                (481, b"IDNO", 1),
                (555, b"IDNO", 1),
            ] {
                for value in [
                    f64::NAN,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    9_223_372_036_854_775_808.0,
                ] {
                    let (result, keys, effects) = numbered_bits(
                        version,
                        b"CG",
                        field,
                        flag,
                        &[value.to_bits() as i64],
                        draws,
                        2,
                    );
                    assert!(result.is_err(), "{version} {value} draws={draws}");
                    assert!(keys.is_empty());
                    assert_eq!(effects, 0);
                }
            }
        }
    }
}
