use std::collections::HashSet;

use super::{
    Fault, Operands, Program, Record, SavedValue, State, encode_values, format, kind, pack, take,
    unpack, value_codec,
};

pub(super) fn has_flags(input: &Operands<'_, '_>) -> bool {
    input.args.iter().any(|arg| {
        input
            .command
            .arguments
            .get(usize::from(arg.id))
            .is_some_and(|definition| definition.name.starts_with(b"G_"))
    })
}

pub(super) fn load_arguments<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
) -> Result<bool, Fault> {
    if input.command.name != b"LOAD" || !has_flags(input) {
        return Ok(false);
    }
    if !matches!(input.script.header.version, 481 | 555) {
        return Err(Fault::Unsupported("group loads in this script version"));
    }
    let present = |name: &[u8]| {
        input.args.iter().any(|arg| {
            input
                .command
                .arguments
                .get(usize::from(arg.id))
                .is_some_and(|definition| definition.name == name)
        })
    };
    if [b"ID".as_slice(), b"IDNO", b"LET"]
        .iter()
        .any(|name| present(name))
    {
        return Err(Fault::Unsupported(
            "destination operands with group load flags",
        ));
    }
    if present(b"FILE") && present(b"MEM") {
        return Err(Fault::Unsupported("combined FILE and MEM group load"));
    }
    // These flags still pass through the parser, even though kind2 already
    // carries its destination slots. Keep descriptor order before any I/O.
    for arg in input.args {
        let definition = input
            .command
            .arguments
            .get(usize::from(arg.id))
            .ok_or(Fault::Invalid("group load operand"))?;
        if definition.name.starts_with(b"G_")
            && !matches!(
                definition.name,
                b"G_INT"
                    | b"G_INT2"
                    | b"G_INT3"
                    | b"G_INT4"
                    | b"G_FLT"
                    | b"G_FLT2"
                    | b"G_FLT3"
                    | b"G_FLT4"
                    | b"G_STR"
                    | b"G_STR2"
                    | b"G_STR3"
                    | b"G_STR4"
            )
        {
            return Err(Fault::Unsupported("group load selector"));
        }
        if matches!(definition.name, b"SET" | b"LET") {
            input.place(program, state, definition.name)?;
            continue;
        }
        let value = program.evaluate(
            state,
            input.id,
            arg.value_type,
            super::super::expression_bytes(input.script, arg)?,
        )?;
        if definition.name.starts_with(b"G_") && definition.flags == 3 {
            let value = super::super::value::numeric_value(1, value).int()?;
            if value as u32 > 1 {
                return Err(Fault::Invalid("group load flag range"));
            }
        }
    }
    Ok(true)
}

pub(super) fn selection(input: &Operands<'_, '_>) -> Result<Option<(u8, u32)>, Fault> {
    let mut selected = (0, 0);
    for (kind, names) in [
        (1, [b"G_INT".as_slice(), b"G_INT2", b"G_INT3", b"G_INT4"]),
        (2, [b"G_FLT".as_slice(), b"G_FLT2", b"G_FLT3", b"G_FLT4"]),
        (3, [b"G_STR".as_slice(), b"G_STR2", b"G_STR3", b"G_STR4"]),
    ] {
        for (class, name) in (1..=4).zip(names) {
            if input.argument(name).is_some() {
                selected.0 = selected.0.max(class);
                selected.1 = selected.1.max(kind);
            }
        }
    }
    if !has_flags(input) {
        return Ok(None);
    }
    if !matches!(input.script.header.version, 481 | 555) {
        return Err(Fault::Unsupported("group saves in this script version"));
    }
    if selected.0 == 0 {
        return Err(Fault::Unsupported("group save selector"));
    }
    if input.command.name == b"LOAD" {
        return Ok(None);
    }
    if input.command.name != b"SAVE" {
        return Err(Fault::Unsupported("group save records"));
    }
    Ok(Some(selected))
}

pub(super) fn encode(
    state: &State<'_>,
    version: u32,
    selected: (u8, u32),
) -> Result<Record, Fault> {
    let variables = state
        .runtime_variables
        .as_ref()
        .ok_or(Fault::Unsupported("group variable storage"))?;
    let mut entries = Vec::new();
    for (&slot, variable) in &variables.slots {
        let class = variable
            .definition
            .map_or(0, |index| state.declarations.rows()[index].extension);
        let Some(data) = &variable.data else { continue };
        if class == selected.0 && kind(data.flat_value(0)) == selected.1 {
            if slot > i16::MAX as u16 {
                return Err(Fault::Unsupported("negative group load slot"));
            }
            if slot < 1000 && selected.1 == 3 {
                return Err(Fault::Unsupported("system string group snapshots"));
            }
            entries.try_reserve(1).map_err(Fault::Allocation)?;
            entries.push((slot, data));
        }
    }
    entries.sort_unstable_by_key(|(slot, _)| *slot);
    let mut payload = Vec::new();
    let mut raw_length = 0usize;
    for (slot, variable) in entries {
        let raw = encode_values(variable.sizes(), variable.flat_len(), version, |index| {
            variable.flat_value(index)
        })?;
        raw_length = raw_length
            .checked_add(12 + raw.len())
            .filter(|&n| n <= format::MAX_FILE)
            .ok_or(Fault::Invalid("group decoded byte limit"))?;
        let packed = pack(&raw, value_codec(version)?)?;
        payload
            .len()
            .checked_add(12 + packed.len())
            .filter(|&n| n <= format::MAX_FILE)
            .ok_or(Fault::Invalid("group packed byte limit"))?;
        payload
            .try_reserve_exact(12 + packed.len())
            .map_err(Fault::Allocation)?;
        payload.extend([0, 1]);
        payload.extend(slot.to_le_bytes());
        payload.extend((packed.len() as u32).to_le_bytes());
        payload.extend((raw.len() as u32).to_le_bytes());
        payload.extend(packed);
    }
    Ok(Record {
        kind: 2,
        aux: 1,
        variable: 0,
        raw_length: raw_length as u32,
        payload,
    })
}

pub(super) fn apply(state: &mut State<'_>, version: u32, record: Record) -> Result<(), Fault> {
    if !matches!(version, 481 | 555) {
        return Err(Fault::Unsupported("group loads in this script version"));
    }
    let mut bytes = record.payload.as_slice();
    let mut entries = Vec::new();
    let mut slots = HashSet::new();
    let mut total = 0usize;
    while !bytes.is_empty() {
        let header = take(&mut bytes, 12)?;
        if header[0] != 0 {
            return Err(Fault::Unsupported("non-value inner group record"));
        }
        let slot = i16::from_le_bytes([header[2], header[3]]);
        if slot < 0 {
            return Err(Fault::Invalid("negative group variable slot"));
        }
        let slot = slot as u16;
        slots.try_reserve(1).map_err(Fault::Allocation)?;
        if !slots.insert(slot) {
            return Err(Fault::Invalid("duplicate group variable slot"));
        }
        let packed = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let length = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
        total = total
            .checked_add(12)
            .and_then(|n| n.checked_add(length))
            .filter(|&n| n <= format::MAX_FILE)
            .ok_or(Fault::Invalid("group decoded byte limit"))?;
        let raw = unpack(take(&mut bytes, packed)?, length, value_codec(version)?)?;
        let value = SavedValue::read(&raw, version)?;
        entries.try_reserve(1).map_err(Fault::Allocation)?;
        entries.push((slot, value));
    }
    let variables = state
        .runtime_variables
        .as_mut()
        .ok_or(Fault::Unsupported("group variable storage"))?;
    let place = super::Place {
        slot: 0,
        prefix: b'@',
        selection: super::Selection::Array,
    };
    // Decode, validate and reserve every distinct target before changing cells.
    for (slot, value) in &entries {
        let target = variables
            .slots
            .get_mut(slot)
            .and_then(|entry| entry.data.as_mut())
            .ok_or(Fault::Variable(*slot))?;
        value.validate(target, &place)?;
        target.reserve_cells(value.values.len())?;
    }
    for (slot, value) in entries {
        let target = variables
            .slots
            .get_mut(&slot)
            .and_then(|entry| entry.data.as_mut())
            .ok_or(Fault::Variable(slot))?;
        value.apply(target, &place)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::{Place, Program, Selection, Value};
    use crate::ybn::{Commands, Labels, Variable, VariableInitial, VariableScope, Variables};
    use std::collections::HashMap;

    fn with_state(action: impl for<'a> FnOnce(&Program<'a>, &mut State<'a>)) {
        let scripts = HashMap::new();
        let commands = Commands {
            reserved: 0,
            commands: vec![],
            trailing: &[],
        };
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![],
        };
        let variables = Variables {
            variables: vec![
                Variable {
                    scope: VariableScope::Global,
                    extension: 1,
                    script_id: 0,
                    slot: 10,
                    dimensions: vec![],
                    initial: VariableInitial::Integer(73),
                },
                Variable {
                    scope: VariableScope::Global,
                    extension: 1,
                    script_id: 0,
                    slot: 1000,
                    dimensions: vec![],
                    initial: VariableInitial::Integer(17),
                },
                Variable {
                    scope: VariableScope::Global,
                    extension: 1,
                    script_id: 0,
                    slot: 1001,
                    dimensions: vec![],
                    initial: VariableInitial::Float(18.5),
                },
            ],
        };
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        };
        let mut state = crate::vm::ymv::tests::state(&program, 555);
        program.activate_variables(&mut state, None).unwrap();
        action(&program, &mut state);
    }

    fn inner(slot: u16, dimensions: &[u32], values: &[Value<'static>]) -> Vec<u8> {
        let raw = encode_values(dimensions, values.len(), 555, |index| &values[index]).unwrap();
        let packed = pack(&raw, value_codec(555).unwrap()).unwrap();
        let mut bytes = vec![0, 1];
        bytes.extend(slot.to_le_bytes());
        bytes.extend((packed.len() as u32).to_le_bytes());
        bytes.extend((raw.len() as u32).to_le_bytes());
        bytes.extend(packed);
        bytes
    }

    fn record(parts: &[Vec<u8>]) -> Record {
        Record {
            kind: 2,
            aux: 1,
            variable: 0,
            raw_length: 0,
            payload: parts.concat(),
        }
    }

    fn unchanged(program: &Program<'_>, state: &State<'_>) {
        for (slot, expected) in [(1000, Value::Integer(17)), (1001, Value::Float(18.5))] {
            let place = Place {
                slot,
                prefix: b'@',
                selection: Selection::Scalar,
            };
            assert_eq!(program.read(state, 1, &place).unwrap(), expected);
        }
    }

    #[test]
    fn a_late_shape_failure_does_not_change_an_earlier_target() {
        with_state(|program, state| {
            let data = record(&[
                inner(1000, &[], &[Value::Integer(23)]),
                inner(1001, &[2], &[Value::Float(31.25), Value::Float(41.5)]),
            ]);
            assert!(matches!(
                apply(state, 555, data),
                Err(Fault::Invalid("saved value target dimensions"))
            ));
            unchanged(program, state);
        });
    }

    #[test]
    fn malformed_inner_records_leave_all_targets_unchanged() {
        let good = inner(1000, &[], &[Value::Integer(23)]);
        let mut negative = inner(1001, &[], &[Value::Float(31.25)]);
        negative[2..4].copy_from_slice(&0x8000u16.to_le_bytes());
        let mut other_kind = inner(1001, &[], &[Value::Float(31.25)]);
        other_kind[0] = 1;
        let mut over_budget = vec![0, 1, 0xe9, 3];
        over_budget.extend(0u32.to_le_bytes());
        over_budget.extend((format::MAX_FILE as u32).to_le_bytes());
        for tail in [vec![0], negative, other_kind, good.clone(), over_budget] {
            with_state(|program, state| {
                assert!(apply(state, 555, record(&[good.clone(), tail])).is_err());
                unchanged(program, state);
            });
        }
    }

    #[test]
    fn numeric_groups_read_backing_without_refreshing_system_getters() {
        with_state(|program, state| {
            let place = Place {
                slot: 10,
                prefix: b'@',
                selection: Selection::Scalar,
            };
            assert_eq!(
                program.read(state, 1, &place).unwrap(),
                Value::Float(std::f64::consts::PI)
            );
            let encoded = encode(state, 555, (1, 1)).unwrap();
            assert_eq!(&encoded.payload[2..4], &10u16.to_le_bytes());
            let size = u32::from_le_bytes(encoded.payload[4..8].try_into().unwrap()) as usize;
            let raw_size = u32::from_le_bytes(encoded.payload[8..12].try_into().unwrap()) as usize;
            let raw = unpack(
                &encoded.payload[12..12 + size],
                raw_size,
                value_codec(555).unwrap(),
            )
            .unwrap();
            assert_eq!(u32::from_le_bytes(raw[..4].try_into().unwrap()), 1);
            assert_eq!(i64::from_le_bytes(raw[12..20].try_into().unwrap()), 73);
        });
    }
}
