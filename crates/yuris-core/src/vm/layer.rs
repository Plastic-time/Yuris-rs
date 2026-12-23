use super::native::Operands;
use super::value::{Bytes, Value};
use super::{Fault, Host, Program, State, VisualResult, destination_bytes};
use crate::ybn::ArgumentKind;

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
    /// Creates a 1x1 image unless the layer exists.
    Ensure,
    /// Gives the destination the selected part of this image. Absent
    /// endpoints select the whole image.
    Copy {
        destination: &'a [u8],
        area: [Option<i64>; 4],
        properties: bool,
    },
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
    rules: crate::vm::value::NumericRules,
}

impl<'a> VisualOperand<'a> {
    pub fn new(name: &'a [u8], value: VisualResult) -> Self {
        Self {
            name,
            assignment: 0,
            rules: crate::vm::value::NumericRules::Legacy,
            value: match value {
                VisualResult::Unchanged => None,
                VisualResult::Integer(value) => Some(Value::Integer(value)),
                VisualResult::Text(bytes) => Some(Value::String(Bytes::Owned(bytes.into()))),
                VisualResult::DialogInput { .. } | VisualResult::Closed => None,
            },
        }
    }

    pub fn integer(&self) -> Option<i64> {
        self.value.as_ref()?.int_at(self.rules).ok()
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
            Some(program.evaluate(state, input.id, arg.value_type, bytes)?)
        } else {
            None
        };
        let boolean = input.command.name == b"CGACT"
            && cgact_field(input.script.header.version, name)
            && definition.is_some_and(|definition| definition.flags == 3);
        if layer_command(input.command.name) && layer_number(name) || boolean {
            if let (Some(definition), Some(value)) = (definition, value.as_mut()) {
                let integer = value.fistp_int()?;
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
        if input.command.name == b"WINDOW" && name == b"MENUID" && state.menus.is_some() {
            operands.retain(|operand: &VisualOperand<'_>| operand.name != name);
        }
        operands.push(VisualOperand {
            name,
            assignment: arg.assignment,
            value,
            rules: state.rules,
        });
    }
    if input.command.name == b"WINDOW"
        && let Some(menus) = &state.menus
        && let Some(operand) = operands
            .iter_mut()
            .find(|operand| operand.name == b"MENUID")
        && let Some(Value::String(value)) = &operand.value
    {
        operand.value = Some(Value::String(Bytes::owned(
            menus.window_id(value.clone())?,
        )?));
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
            let value = program.evaluate(
                state,
                input.id,
                arg.value_type,
                destination_bytes(input.script, arg)?,
            )?;
            let integer = value.fistp_int()?;
            check_layer_number(definition.flags, integer)?;
        }
    }
    let Some(id) = input.argument(b"ID") else {
        return Ok(false);
    };
    // The renderer already ran the command through `visual`. Only the fields
    // whose type it does not check are evaluated again.
    if host.draws()
        && input.command.name != b"CGINFO"
        && (id.kind, id.value_type, id.assignment) == (ArgumentKind::Expression, 3, 0)
        && (input.command.name == b"CGACT"
            || [b"X".as_slice(), b"Y", b"SX", b"SY", b"E"]
                .into_iter()
                .all(|name| input.argument(name).is_none()))
    {
        return Ok(true);
    }
    let field = number_fields(input.script.header.version)[0];
    let resolved = resolved_name(program, state, input, b"ID", field)?;
    let query = |name: &[u8]| input.argument(name).is_some();
    if input.command.name == b"CGACT" {
        if !host.draws() {
            act(program, state, input, &resolved, host)?;
        }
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
            create: query(b"FILE")
                || query(b"RID")
                || resolved.ends_with(b"/") && (query(b"SX") || query(b"SY")),
            x: operand(b"X")?,
            y: operand(b"Y")?,
            width: operand(b"SX")?,
            height: operand(b"SY")?,
            enabled: operand(b"E")?,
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

/// Whether a CGACT that is not drawn finds its image. The original builds
/// return before every other effect when it does not.
pub(super) fn act_target_exists<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<bool, Fault> {
    let version = input.script.header.version;
    let name = resolved_name(program, state, input, b"ID", number_fields(version)[0])?;
    let found = host.layer(&name, 0, LayerOperation::Query(b"EXIST"));
    Ok(found.map_err(Fault::Host)? != Some(0))
}

fn number_fields(version: u32) -> [&'static [u8]; 4] {
    match version {
        247 | 290 => [b"NO", b"NO2", b"NO3", b"NO4"],
        481 | 555 => [b"IDNO", b"IDNO2", b"IDNO3", b"IDNO4"],
        _ => [b""; 4],
    }
}

/// What a script can query after a CGACT that is not drawn.
fn act<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
    name: &[u8],
    host: &mut impl Host,
) -> Result<(), Fault> {
    let version = input.script.header.version;
    let query = |name: &[u8]| input.argument(name).is_some();
    let legacy = matches!(version, 247 | 290);
    let fields = number_fields(version);
    // The old builds also accept a number without a name. The modern ones
    // resolve every name up to the last supplied one.
    let supplied = |index: usize| {
        let id = [b"ID2".as_slice(), b"ID3", b"ID4"][index];
        query(id) || legacy && query(fields[index + 1])
    };
    let last = (0..3).rev().find(|&index| supplied(index));
    let mut names = Vec::new();
    for index in 0..last.map_or(0, |last| last + 1) {
        let id = [b"ID2".as_slice(), b"ID3", b"ID4"][index];
        let other = resolved_name(program, state, input, id, fields[index + 1])?;
        if supplied(index) || !legacy {
            if other.ends_with(b"/") {
                return Err(Fault::Invalid("CGACT destination names a group"));
            }
            host.layer(&other, 0, LayerOperation::Ensure)
                .map_err(Fault::Host)?;
        }
        names.push(other);
    }
    let destination = names.first().filter(|_| !legacy || supplied(0));
    let operations = cgact_operations(version, query);
    if operations.prefix().any(|op| op == b"TEXT") && !query(b"SETSTR") {
        return Ok(());
    }
    let operand = |name: &[u8]| -> Result<Option<i64>, Fault> {
        query(name)
            .then(|| input.int(program, state, name, 0))
            .transpose()
    };
    let (layer, operation) = match operations.terminal {
        Some(b"SIZE" | b"SIZE2" | b"SIZE3" | b"SIZE4" | b"SIZE5") => (
            destination.map_or(name, Vec::as_slice),
            LayerOperation::Change(LayerChange {
                width: operand(b"SX")?,
                height: operand(b"SY")?,
                ..LayerChange::default()
            }),
        ),
        Some(op @ (b"COPY" | b"COPY2")) => (
            name,
            LayerOperation::Copy {
                destination: destination.ok_or(Fault::Invalid("CGACT COPY requires ID2"))?,
                area: [
                    operand(b"X")?,
                    operand(b"Y")?,
                    operand(b"X2")?,
                    operand(b"Y2")?,
                ],
                properties: op == b"COPY",
            },
        ),
        Some(op @ (b"SWAP" | b"SWAP2")) => (
            name,
            LayerOperation::Swap {
                destination: destination.ok_or(Fault::Invalid("CGACT SWAP requires ID2"))?,
                restore_presentation: op == b"SWAP2",
            },
        ),
        _ => return Ok(()),
    };
    host.layer(layer, 0, operation).map_err(Fault::Host)?;
    Ok(())
}

pub(super) fn saved_image_name<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
) -> Result<Vec<u8>, Fault> {
    let mut id = None;
    let mut number = None;
    // 247 and 290 name the number NO, and accept it without an ID.
    let older = matches!(input.script.header.version, 247 | 290);
    let number_field: &[u8] = if older { b"NO" } else { b"IDNO" };
    // Native SAVE/LOAD parses expressions before entering its image lookup.
    // SET/LET are descriptors: validate their indices without reading a cell.
    for arg in input.args {
        let definition = input
            .command
            .arguments
            .get(usize::from(arg.id))
            .ok_or(Fault::Invalid("image save/load operand"))?;
        if matches!(definition.name, b"SET" | b"LET") {
            input.place(program, state, definition.name)?;
            continue;
        }
        let value = program.evaluate(
            state,
            input.id,
            arg.value_type,
            super::expression_bytes(input.script, arg)?,
        )?;
        match definition.name {
            b"ID" => id = Some(value.string()?),
            name if name == number_field => {
                let value = value.fistp_int()?;
                check_layer_number(definition.flags, value)?;
                number = Some(value);
            }
            _ => {}
        }
    }
    match &id {
        Some(id) => suffixed_name(id.get(), number),
        None if older && number.is_some() => suffixed_name(b"", number),
        None => Err(Fault::Invalid("missing image save/load ID")),
    }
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
            program
                .evaluate(
                    state,
                    input.id,
                    arg.value_type,
                    destination_bytes(input.script, arg)?,
                )?
                .fistp_int()
        })
        .transpose()?;
    suffixed_name(id, number)
}

fn suffixed_name(id: &[u8], number: Option<i64>) -> Result<Vec<u8>, Fault> {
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
            | b"MNO"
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_operands_keep_the_evaluating_versions_integer_conversion() {
        for (rules, expected) in [
            (crate::vm::value::NumericRules::Version500, i64::MIN),
            (crate::vm::value::NumericRules::Legacy, i64::MAX),
        ] {
            let operand = VisualOperand {
                name: b"X",
                assignment: 0,
                value: Some(Value::Float(2f64.powi(63))),
                rules,
            };
            assert_eq!(operand.integer(), Some(expected));
        }
    }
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
        let mut operands = vec![(b"ID".as_slice(), 0, 3, text("x"))];
        operands.extend(
            values
                .iter()
                .map(|&value| (field, flag, kind, number(value, kind))),
        );
        let host = Capture {
            draws,
            ..Capture::default()
        };
        let (result, host) = layer_command_run(version, command_name, operands, host);
        let keys = host.calls.into_iter().map(|call| (call.0, call.1));
        (result, keys.collect(), host.visuals.len())
    }

    #[test]
    fn a_drawn_cg_still_rejects_a_position_that_is_not_a_number() {
        for (value, valid) in [(number(3, 1), true), (text("3"), false)] {
            let kind = if valid { 1 } else { 3 };
            let operands = vec![(b"ID".as_slice(), 0, 3, text("x")), (b"X", 0, kind, value)];
            let host = Capture {
                draws: true,
                ..Capture::default()
            };
            let (result, _) = layer_command_run(481, b"CG", operands, host);
            assert_eq!(result.is_ok(), valid);
        }
    }

    fn text(value: &str) -> Vec<u8> {
        let mut bytes = vec![b'M', value.len() as u8 + 2, 0, b'"'];
        bytes.extend(value.as_bytes());
        bytes.push(b'"');
        bytes
    }

    fn number(value: i64, kind: u8) -> Vec<u8> {
        let mut bytes = if kind == 2 { b"F\x08\0" } else { b"L\x08\0" }.to_vec();
        bytes.extend(value.to_le_bytes());
        bytes
    }

    #[derive(Clone, Debug, PartialEq)]
    enum Call {
        Change([Option<i64>; 5], bool),
        Swap(Vec<u8>, bool),
        Copy(Vec<u8>, [Option<i64>; 4], bool),
        Ensure,
        Other,
    }

    #[derive(Default)]
    struct Capture {
        draws: bool,
        missing: bool,
        calls: Vec<(Vec<u8>, i64, Call)>,
        visuals: Vec<Vec<(Vec<u8>, Option<i64>)>>,
    }

    impl Host for Capture {
        fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
            Ok(())
        }
        fn draws(&self) -> bool {
            self.draws
        }
        fn visual(&mut self, _: Site, command: VisualCommand<'_>) -> io::Result<()> {
            let operands = command.operands.iter();
            self.visuals.push(
                operands
                    .map(|operand| (operand.name.to_vec(), operand.integer()))
                    .collect(),
            );
            Ok(())
        }
        fn layer(
            &mut self,
            id: &[u8],
            number: i64,
            operation: LayerOperation<'_>,
        ) -> io::Result<Option<i64>> {
            let call = match operation {
                LayerOperation::Change(change) => Call::Change(
                    [
                        change.x,
                        change.y,
                        change.width,
                        change.height,
                        change.enabled,
                    ],
                    change.create,
                ),
                LayerOperation::Swap {
                    destination,
                    restore_presentation,
                } => Call::Swap(destination.to_vec(), restore_presentation),
                LayerOperation::Copy {
                    destination,
                    area,
                    properties,
                } => Call::Copy(destination.to_vec(), area, properties),
                LayerOperation::Ensure => Call::Ensure,
                LayerOperation::Query(b"EXIST") => return Ok(Some(i64::from(!self.missing))),
                _ => Call::Other,
            };
            self.calls.push((id.to_vec(), number, call));
            Ok(None)
        }
    }

    /// Runs one command. An operand is its field, flag, value kind and expression.
    fn layer_command_run(
        version: u32,
        command_name: &'static [u8],
        operands: Vec<(&'static [u8], u8, u8, Vec<u8>)>,
        mut host: Capture,
    ) -> (Result<Stop, crate::vm::Error>, Capture) {
        let mut definitions = Vec::<CommandArgument<'static>>::new();
        let mut data = Vec::new();
        let mut descriptors = Vec::new();
        for (name, flags, kind, expression) in operands {
            let id = definitions
                .iter()
                .position(|definition| definition.name == name)
                .unwrap_or_else(|| {
                    definitions.push(CommandArgument {
                        name,
                        type_code: u8::from(kind == 3),
                        flags,
                    });
                    definitions.len() - 1
                });
            let offset = data.len() as u32;
            descriptors.push((id as u16, kind, 0u8, expression.len() as u32, offset));
            data.extend(expression);
        }
        let commands = Commands {
            reserved: 0,
            commands: vec![
                Command {
                    name: command_name,
                    arguments: definitions,
                },
                Command {
                    name: b"END",
                    arguments: vec![],
                },
            ],
            trailing: &[],
        };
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
        (program.run(&mut host, Limits::default()), host)
    }

    const VERSIONS: [u32; 5] = [247, 290, 481, 500, 555];

    /// Runs one CGACT on the image x without drawing.
    fn cgact(
        version: u32,
        names: &[(&'static [u8], &str)],
        fields: &[(&'static [u8], i64)],
        missing: bool,
    ) -> (Result<Stop, crate::vm::Error>, Capture) {
        let mut operands = vec![(b"ID".as_slice(), 0, 3, text("x"))];
        for &(name, value) in names {
            operands.push((name, 0, 3, text(value)));
        }
        for &(name, value) in fields {
            operands.push((name, 0, 1, number(value, 1)));
        }
        let host = Capture {
            missing,
            ..Capture::default()
        };
        layer_command_run(version, b"CGACT", operands, host)
    }

    fn ensure(name: &str) -> (Vec<u8>, i64, Call) {
        (name.as_bytes().to_vec(), 0, Call::Ensure)
    }

    #[test]
    fn cgact_without_drawing_changes_what_the_operation_writes() {
        for version in VERSIONS {
            let later = version != 247;
            let change = Call::Change([None, None, Some(7), Some(5), None], false);
            let copy = |all| Call::Copy(b"y".to_vec(), [Some(1), None, Some(3), None], all);
            for (operation, call) in [
                (b"SIZE".as_slice(), Some((b"y", change.clone()))),
                (b"SIZE2", Some((b"y", change.clone()))),
                (b"SIZE3", Some((b"y", change.clone()))),
                (b"SIZE4", later.then_some((b"y", change.clone()))),
                (b"SIZE5", later.then_some((b"y", change))),
                (b"COPY", Some((b"x", copy(true)))),
                (b"COPY2", Some((b"x", copy(false)))),
                (b"SWAP", Some((b"x", Call::Swap(b"y".to_vec(), false)))),
                (b"SWAP2", Some((b"x", Call::Swap(b"y".to_vec(), true)))),
                (b"MONO", None),
                (b"TRANSITION", None),
            ] {
                let mut fields = vec![(operation, 0), (b"SX".as_slice(), 7), (b"SY", 5)];
                fields.extend([(b"X".as_slice(), 1), (b"X2", 3)]);
                let (result, host) = cgact(version, &[(b"ID2", "y")], &fields, false);
                result.unwrap();
                // Every named image exists before the operation runs.
                let mut calls = vec![ensure("y")];
                calls.extend(call.map(|(name, call)| (name.to_vec(), 0, call)));
                assert_eq!(host.calls, calls, "{version} {}", operation.escape_ascii());
            }
        }
    }

    #[test]
    fn cgact_without_drawing_does_nothing_when_its_image_is_missing() {
        for version in VERSIONS {
            for operation in [b"TEXT".as_slice(), b"COPY", b"SWAP", b"SIZE", b"SET"] {
                for names in [&[][..], &[(b"ID2".as_slice(), "g/")]] {
                    let (result, host) = cgact(version, names, &[(operation, 1)], true);
                    result.unwrap();
                    assert_eq!(host.calls, [], "{version}");
                    assert!(host.visuals.is_empty(), "{version}");
                }
            }
        }
    }

    #[test]
    fn cgact_without_drawing_swaps_and_copies_only_with_a_destination() {
        for version in VERSIONS {
            let legacy = matches!(version, 247 | 290);
            for operation in [b"SWAP".as_slice(), b"SWAP2", b"COPY", b"COPY2"] {
                let (result, host) = cgact(version, &[], &[(operation, 1)], false);
                assert!(result.is_err(), "{version}");
                assert_eq!(host.calls, [], "{version}");
                // The old builds can name the destination by its number alone.
                let field = if legacy { b"NO2".as_slice() } else { b"IDNO2" };
                let fields = [(operation, 1), (field, 3)];
                let (result, host) = cgact(version, &[], &fields, false);
                assert_eq!(result.is_ok(), legacy, "{version}");
                assert_eq!(host.calls.len(), if legacy { 2 } else { 0 }, "{version}");
                assert!(host.calls.first().is_none_or(|call| *call == ensure(".3")));
            }
        }
    }

    #[test]
    fn cgact_without_drawing_creates_the_other_images_it_names() {
        for version in VERSIONS {
            let legacy = matches!(version, 247 | 290);
            for (names, modern, old) in [
                (&[][..], &[][..], &[][..]),
                (&[(b"ID2".as_slice(), "b")], &["b"], &["b"]),
                (&[(b"ID3", "c")], &["", "c"], &["c"]),
                (&[(b"ID4", "d")], &["", "", "d"], &["d"]),
                (
                    &[(b"ID2", "b"), (b"ID4", "d")],
                    &["b", "", "d"],
                    &["b", "d"],
                ),
            ] {
                let expected = if legacy { old } else { modern };
                let expected: Vec<_> = expected.iter().map(|name| ensure(name)).collect();
                // TEXT without a string ends the command, whatever follows.
                for fields in [
                    &[][..],
                    &[(b"TEXT".as_slice(), 1)],
                    &[(b"TEXT", 1), (b"COPY", 1)],
                ] {
                    let (result, host) = cgact(version, names, fields, false);
                    result.unwrap();
                    assert_eq!(host.calls, expected, "{version} {names:?}");
                    assert_eq!(host.visuals.len(), 1);
                }
                // A supplied string lets the copy run.
                if let Some(first) = expected.first().filter(|call| **call != ensure("")) {
                    let mut names = names.to_vec();
                    names.push((b"SETSTR", ""));
                    let fields = [(b"TEXT".as_slice(), 1), (b"COPY", 1)];
                    let (_, host) = cgact(version, &names, &fields, false);
                    let copied = names[0].0 == b"ID2" || !legacy;
                    assert_eq!(host.calls.first(), Some(first));
                    assert_eq!(host.calls.len(), expected.len() + usize::from(copied));
                }
            }
            for field in [b"ID2".as_slice(), b"ID3", b"ID4"] {
                let (result, _) = cgact(version, &[(field, "g/")], &[(b"COPY", 1)], false);
                assert!(result.is_err(), "{version}");
            }
        }
    }

    #[test]
    fn cg_without_drawing_creates_an_image_from_a_file_and_a_group_from_a_size() {
        for version in VERSIONS {
            for (name, field, creates) in [
                ("x", b"FILE".as_slice(), true),
                ("x", b"SX", false),
                ("x", b"SY", false),
                ("x", b"X", false),
                ("g/", b"SX", true),
                ("g/", b"SY", true),
                ("g/", b"X", false),
            ] {
                let mut operands = vec![(b"ID".as_slice(), 0, 3, text(name))];
                operands.push(if field == b"FILE" {
                    (field, 0, 3, text(""))
                } else {
                    (field, 0, 1, number(3, 1))
                });
                let (result, host) =
                    layer_command_run(version, b"CG", operands, Capture::default());
                result.unwrap();
                let Call::Change(_, create) = host.calls[0].2 else {
                    panic!("{:?}", host.calls);
                };
                assert_eq!(create, creates, "{version} {name} {}", field.escape_ascii());
            }
        }
    }

    #[test]
    fn layer_numbers_vm_ignore_the_suffix_fields_of_500() {
        for field in [b"IDNO".as_slice(), b"NO"] {
            let (result, keys, _) = numbered_command(500, b"CG", field, 0, &[3], false);
            result.unwrap();
            assert_eq!(keys, [(b"x".to_vec(), 0)]);
        }
    }

    #[test]
    fn a_repeated_number_or_switch_reaches_the_renderer_once_with_its_last_value() {
        for (command, field, flag) in [
            (b"CG".as_slice(), b"IDNO".as_slice(), 1),
            (b"CGACT", b"IDNO2", 1),
            (b"CGACT", b"COPY", 3),
        ] {
            let operands = vec![
                (b"ID".as_slice(), 0, 3, text("x")),
                (field, flag, 1, number(1, 1)),
                (field, flag, 1, number(0, 1)),
            ];
            let host = Capture {
                draws: true,
                ..Capture::default()
            };
            let (result, host) = layer_command_run(555, command, operands, host);
            result.unwrap();
            let expected = vec![(b"ID".to_vec(), None), (field.to_vec(), Some(0))];
            assert_eq!(host.visuals, [expected], "{}", field.escape_ascii());
        }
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
                (247, b"CG", b"MNO", 2, &[0]),
                (290, b"CG", b"MNO", 2, &[0]),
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
