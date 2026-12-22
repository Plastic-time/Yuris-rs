use super::native::Operands;
use super::value::Selection;
use super::{Fault, Host, Program, State};

const INDEX_END: usize = 0x1010;
const VALUE_COUNT: usize = 256 * 256;
const RAW_BYTES: usize = 20 + VALUE_COUNT * 8;

pub(super) fn load<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    host: &impl Host,
) -> Result<bool, Fault> {
    let Some(bytes) = host.config_data() else {
        return Ok(false);
    };
    if input.argument(b"DNO").is_none()
        || input.argument(b"FILE").is_none()
        || input.argument(b"LET").is_none()
        || input.int(program, state, b"DNO", 0)? != 1
        || input.value(program, state, b"FILE")?.string()?.get() != b"config.sd"
    {
        return Ok(false);
    }
    let place = input.place(program, state, b"LET")?;
    if place.prefix != b'@' || place.slot != 1173 || place.selection != Selection::Array {
        return Ok(false);
    }
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(Fault::Invalid("config snapshot exceeds 8 MiB"));
    }
    let Some(values) = integers(bytes)? else {
        return Ok(true);
    };
    let declaration = state
        .variable_definition(input.id, place.slot)?
        .ok_or(Fault::Variable(place.slot))?;
    if state.frame.locals.contains_key(&(input.id, place.slot))
        || !matches!(
            state.declarations.global_kind(declaration),
            Some((b"G_INT", _))
        )
    {
        return Err(Fault::Invalid(
            "config target must be a global integer matrix",
        ));
    }
    program
        .variable_mut(state, input.id, place.slot)?
        .load_config_integers(&values)?;
    Ok(true)
}

/// Read only the fixed integer matrix in config.sd DNO 1.
pub(super) fn integers(bytes: &[u8]) -> Result<Option<Vec<i64>>, Fault> {
    if bytes.get(..4) != Some(b"YSSD") || word(bytes, 4)? != 0x1e0 {
        return Err(Fault::Invalid("unsupported config save header"));
    }
    if bytes.len() < INDEX_END || word(bytes, 12)? != 1024 {
        return Err(Fault::Invalid("invalid config save index"));
    }
    let offset = usize::try_from(word(bytes, 16)?)
        .map_err(|_| Fault::Invalid("config record offset overflow"))?;
    if offset == 0 {
        return Ok(None);
    }
    if offset < INDEX_END {
        return Err(Fault::Invalid("config record overlaps the index"));
    }
    let header = range(bytes, offset, 16)?;
    if word(header, 0)? != 1 || header[4] != 0 || u16::from_le_bytes([header[6], header[7]]) != 1173
    {
        return Err(Fault::Invalid("unsupported config save record"));
    }
    // Byte 5 has an unresolved role. This path selects raw Snappy explicitly.
    if word(header, 12)? != RAW_BYTES as u32 {
        return Err(Fault::Invalid("invalid config decoded size"));
    }
    let length = usize::try_from(word(header, 8)?)
        .map_err(|_| Fault::Invalid("config packed length overflow"))?;
    let start = offset
        .checked_add(16)
        .ok_or(Fault::Invalid("config packed offset overflow"))?;
    let raw = unpack(range(bytes, start, length)?)?;
    if word(&raw, 0)? != 1
        || word(&raw, 4)? != 2
        || word(&raw, 8)? != 256
        || word(&raw, 12)? != 256
        || word(&raw, 16)? != (VALUE_COUNT * 8) as u32
    {
        return Err(Fault::Invalid("unsupported config integer matrix"));
    }
    let mut values = Vec::new();
    values
        .try_reserve_exact(VALUE_COUNT)
        .map_err(Fault::Allocation)?;
    for bytes in raw[20..].as_chunks::<8>().0 {
        values.push(i64::from_le_bytes(*bytes));
    }
    Ok(Some(values))
}

fn range(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8], Fault> {
    let end = offset
        .checked_add(length)
        .ok_or(Fault::Invalid("config byte range overflow"))?;
    bytes
        .get(offset..end)
        .ok_or(Fault::Invalid("truncated config save"))
}

fn word(bytes: &[u8], offset: usize) -> Result<u32, Fault> {
    let bytes = range(bytes, offset, 4)?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn take<'a>(input: &mut &'a [u8], length: usize) -> Result<&'a [u8], Fault> {
    let bytes = range(input, 0, length)?;
    *input = &input[length..];
    Ok(bytes)
}

fn little(input: &mut &[u8], length: usize) -> Result<usize, Fault> {
    let mut value = 0u32;
    for (index, &byte) in take(input, length)?.iter().enumerate() {
        value |= u32::from(byte) << (index * 8);
    }
    usize::try_from(value).map_err(|_| Fault::Invalid("config Snappy field overflow"))
}

fn unpack(mut input: &[u8]) -> Result<Vec<u8>, Fault> {
    let mut length = 0u32;
    for index in 0..5 {
        let byte = take(&mut input, 1)?[0];
        if index == 4 && byte >= 16 {
            return Err(Fault::Invalid("overflowing config Snappy prefix"));
        }
        length |= u32::from(byte & 127) << (index * 7);
        if byte & 128 == 0 {
            break;
        }
    }
    if length != RAW_BYTES as u32 {
        return Err(Fault::Invalid("invalid config Snappy decoded size"));
    }
    // A copy tag produces at most 64 bytes. Literal bytes are already present.
    if RAW_BYTES > input.len().saturating_mul(64) {
        return Err(Fault::Invalid("impossible config Snappy decoded size"));
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(RAW_BYTES)
        .map_err(Fault::Allocation)?;
    while !input.is_empty() {
        let tag = take(&mut input, 1)?[0];
        let kind = tag & 3;
        let (length, offset) = match kind {
            0 => {
                let short = usize::from(tag >> 2);
                let length = if short < 60 {
                    short + 1
                } else {
                    little(&mut input, short - 59)?
                        .checked_add(1)
                        .ok_or(Fault::Invalid("config Snappy literal length overflow"))?
                };
                (length, 0)
            }
            1 => (
                usize::from((tag >> 2) & 7) + 4,
                (usize::from(tag & 0xe0) << 3) | little(&mut input, 1)?,
            ),
            2 => (usize::from(tag >> 2) + 1, little(&mut input, 2)?),
            _ => (usize::from(tag >> 2) + 1, little(&mut input, 4)?),
        };
        if length > RAW_BYTES - output.len() {
            return Err(Fault::Invalid("config Snappy tag exceeds decoded size"));
        }
        if kind == 0 {
            output.extend_from_slice(take(&mut input, length)?);
        } else {
            if offset == 0 || offset > output.len() {
                return Err(Fault::Invalid(
                    "config Snappy copy offset is outside output",
                ));
            }
            for _ in 0..length {
                output.push(output[output.len() - offset]);
            }
        }
    }
    if output.len() != RAW_BYTES {
        return Err(Fault::Invalid("short config Snappy output"));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: usize = 0x1010;
    const COUNT: usize = 256 * 256;
    const RAW: usize = 20 + COUNT * 8;

    fn prefix(mut length: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        while length >= 128 {
            bytes.push((length as u8 & 127) | 128);
            length >>= 7;
        }
        bytes.push(length as u8);
        bytes
    }

    fn literal(output: &mut Vec<u8>, bytes: &[u8], width: usize) {
        if width == 0 {
            assert!(!bytes.is_empty() && bytes.len() <= 60);
            output.push(((bytes.len() - 1) << 2) as u8);
        } else {
            output.push(((59 + width) << 2) as u8);
            output.extend_from_slice(&((bytes.len() - 1) as u32).to_le_bytes()[..width]);
        }
        output.extend_from_slice(bytes);
    }

    fn packed(raw: &[u8]) -> Vec<u8> {
        let mut output = prefix(raw.len());
        literal(&mut output, raw, 3);
        output
    }

    fn raw(values: &[i64]) -> Vec<u8> {
        assert_eq!(values.len(), COUNT);
        let mut bytes = Vec::with_capacity(RAW);
        for word in [1u32, 2, 256, 256, (COUNT * 8) as u32] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    fn file(packed: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; START];
        bytes[..4].copy_from_slice(b"YSSD");
        bytes[4..8].copy_from_slice(&0x1e0u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&2u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&1024u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&(START as u32).to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0, 1]);
        bytes.extend_from_slice(&1173u16.to_le_bytes());
        bytes.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&(RAW as u32).to_le_bytes());
        bytes.extend_from_slice(packed);
        bytes
    }

    fn replace_word(bytes: &[u8], at: usize, value: u32) -> Vec<u8> {
        let mut changed = bytes.to_vec();
        changed[at..at + 4].copy_from_slice(&value.to_le_bytes());
        changed
    }

    fn zero_copies(kind: usize, width: usize) -> Vec<u8> {
        let raw = raw(&vec![0; COUNT]);
        let mut packed = prefix(RAW);
        literal(&mut packed, &raw[..61], width);
        let mut remaining = RAW - 61;
        while remaining > 0 {
            let length = remaining.min(if kind == 1 { 8 } else { 64 });
            if kind == 1 {
                assert!(length >= 4);
                packed.extend_from_slice(&[(((length - 4) << 2) | 1) as u8, 1]);
            } else {
                packed.push((((length - 1) << 2) | kind) as u8);
                packed.extend_from_slice(&1u32.to_le_bytes()[..if kind == 2 { 2 } else { 4 }]);
            }
            remaining -= length;
        }
        packed
    }

    #[test]
    fn startup_config_uses_the_current_slot_definition() {
        use crate::vm::value::{Place, Value};
        use crate::ybn::{
            Command, CommandArgument, Commands, Labels, Script, Variable, VariableInitial,
            VariableScope, Variables,
        };
        use std::collections::HashMap;

        struct ConfigHost(Vec<u8>);
        impl Host for ConfigHost {
            fn word(&mut self, _: crate::vm::Site, _: &[u8]) -> std::io::Result<()> {
                Ok(())
            }

            fn config_data(&self) -> Option<&[u8]> {
                Some(&self.0)
            }
        }
        let commands = Commands {
            reserved: 0,
            commands: vec![Command {
                name: b"LOAD",
                arguments: [b"DNO".as_slice(), b"FILE", b"LET"]
                    .into_iter()
                    .map(|name| CommandArgument {
                        name,
                        type_code: 0,
                        flags: 0,
                    })
                    .collect(),
            }],
            trailing: &[],
        };
        let operands = [
            [b"L\x08\0".as_slice(), &1i64.to_le_bytes()].concat(),
            b"M\x0b\0\"config.sd\"".to_vec(),
            b"v\x03\0@\x95\x04".to_vec(),
        ];
        let mut script = b"YSTB".to_vec();
        let size = operands.iter().map(Vec::len).sum::<usize>();
        for word in [555, 1, 4, 36, size as u32, 4, 0] {
            script.extend(word.to_le_bytes());
        }
        script.extend([0, 3, 0, 0]);
        let mut offset = 0u32;
        for (id, value) in operands.iter().enumerate() {
            script.extend((id as u16).to_le_bytes());
            script.extend([if id == 1 { 3 } else { 1 }, 0]);
            script.extend((value.len() as u32).to_le_bytes());
            script.extend(offset.to_le_bytes());
            offset += value.len() as u32;
        }
        script.extend(operands.concat());
        script.extend(1u32.to_le_bytes());
        let scripts = HashMap::from([(1, Script::read(script, &commands, Some(0)).unwrap())]);
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![],
        };
        let mut values = vec![0; COUNT];
        values[141 * 256 + 1] = 41;
        let host = ConfigHost(file(&packed(&raw(&values))));
        for scope in [
            VariableScope::Global,
            VariableScope::Folder,
            VariableScope::Static,
        ] {
            let variables = Variables {
                variables: [(VariableScope::Global, 17), (scope, 29)]
                    .into_iter()
                    .map(|(scope, value)| Variable {
                        scope,
                        extension: 1,
                        script_id: 1,
                        slot: 1173,
                        dimensions: vec![256, 256],
                        initial: VariableInitial::Integer(value),
                    })
                    .collect(),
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
            program.activate_variables(&mut state, Some(1)).unwrap();
            let script = &scripts[&1];
            let input = Operands {
                script,
                id: 1,
                command: &commands.commands[0],
                args: script.arguments(&script.instructions()[0]),
            };
            let result = load(&program, &mut state, &input, &host);
            let global = scope == VariableScope::Global;
            assert_eq!(result.is_ok(), global, "{scope:?}: {result:?}");
            let place = Place {
                slot: 1173,
                prefix: b'@',
                selection: Selection::Cell([141, 1].into()),
            };
            assert_eq!(
                program.read(&state, 1, &place).unwrap(),
                Value::Integer(if global { 41 } else { 29 })
            );
        }
    }

    #[test]
    fn selected_integer_record_returns_every_i64() {
        let mut values: Vec<i64> = (0..COUNT)
            .map(|index| index as i64 * 0x1_0000_0001 - 5)
            .collect();
        values[256 + 2] = 0x1122_3344_5566_7788;
        values[2 * 256 + 1] = -0x0102_0304_0506_0708;
        values[255 * 256 + 255] = i64::MIN;
        values[141 * 256 + 1] = 41;
        values[141 * 256 + 3] = 900;
        let original = file(&packed(&raw(&values)));
        for unknown in [0, 1, 255] {
            let mut bytes = original.clone();
            bytes[START + 5] = unknown;
            // The unresolved outer word and unrequested DNO do not select a codec.
            bytes[8..12].copy_from_slice(&17u32.to_le_bytes());
            bytes[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
            let decoded = integers(&bytes).unwrap();
            assert_eq!(decoded.as_ref().map(Vec::len), Some(COUNT));
            let decoded = decoded.unwrap();
            assert!(decoded.iter().eq(values.iter()));
            assert_ne!(decoded[256 + 2], decoded[2 * 256 + 1]);
            assert_eq!(decoded[141 * 256 + 1] + 1, 42);
            assert_eq!(decoded[141 * 256 + 3] + 17, 917);
        }
    }

    #[test]
    fn missing_selected_record_is_distinct_from_corruption() {
        let bytes = file(&packed(&raw(&vec![0; COUNT])));
        let absent = replace_word(&bytes, 16, 0);
        assert_eq!(integers(&absent).unwrap(), None);
        for end in [0, 3, 4, 8, 12, 16, START - 1, START + 15] {
            assert!(integers(&bytes[..end]).is_err(), "length {end}");
        }
        let mut changed = bytes.clone();
        changed[0] = b'X';
        assert!(integers(&changed).is_err());
        for (at, value) in [(4, 0xc0), (4, 0x1e1), (12, 512)] {
            assert!(integers(&replace_word(&bytes, at, value)).is_err());
        }
    }

    #[test]
    fn offsets_and_record_identity_are_bounded() {
        let bytes = file(&packed(&raw(&vec![0; COUNT])));
        for offset in [1, START as u32 - 1, bytes.len() as u32, u32::MAX] {
            assert!(integers(&replace_word(&bytes, 16, offset)).is_err());
        }
        for (at, value) in [
            (START, 2),
            (START + 8, u32::MAX),
            (START + 12, RAW as u32 - 1),
            (START + 12, u32::MAX),
        ] {
            assert!(integers(&replace_word(&bytes, at, value)).is_err());
        }
        let mut changed = bytes.clone();
        changed[START + 4] = 1;
        assert!(integers(&changed).is_err());
        changed = bytes;
        changed[START + 6..START + 8].copy_from_slice(&1172u16.to_le_bytes());
        assert!(integers(&changed).is_err());
    }

    #[test]
    fn typed_integer_shape_and_length_are_exact() {
        let raw = raw(&vec![0; COUNT]);
        for (at, value) in [
            (0, 2),
            (4, 0),
            (4, 1),
            (4, 9),
            (4, u32::MAX),
            (8, 128),
            (12, 512),
            (16, 0),
            (16, 8),
            (16, COUNT as u32 * 8 + 8),
        ] {
            let changed = replace_word(&raw, at, value);
            assert!(integers(&file(&packed(&changed))).is_err());
        }
    }

    #[test]
    fn overlapping_snappy_copies_accept_all_three_tags() {
        for kind in 1..=3 {
            for width in 1..=4 {
                let packed = zero_copies(kind, width);
                let decoded = integers(&file(&packed)).unwrap().unwrap();
                assert_eq!(decoded.len(), COUNT);
                assert!(decoded.iter().all(|value| *value == 0));
            }
        }
    }

    #[test]
    fn malformed_snappy_fails_without_unbounded_output() {
        let raw = raw(&vec![0; COUNT]);
        let valid = packed(&raw);
        for end in [0, 1, 2, 3, 4, valid.len() - 1] {
            assert!(integers(&file(&valid[..end])).is_err());
        }
        for wrong_prefix in [
            vec![0x80],
            vec![0xff, 0xff, 0xff, 0xff, 0x10],
            vec![0x80, 0x80, 0x80, 0x80, 0x80, 0],
            prefix(RAW - 1),
            prefix(RAW + 1),
        ] {
            assert!(integers(&file(&wrong_prefix)).is_err());
        }
        for tail in [
            vec![1],
            vec![1, 0],
            vec![2, 0, 0],
            vec![2, 21, 0],
            vec![3, 1, 0, 0],
            vec![252, 255, 255, 255, 255],
        ] {
            let mut packed = prefix(RAW);
            literal(&mut packed, &raw[..20], 0);
            packed.extend_from_slice(&tail);
            assert!(integers(&file(&packed)).is_err());
        }
        // These retain enough tags to reach the copy check after allocation.
        for offset in [0u16, 62] {
            let mut packed = zero_copies(2, 1);
            let first_copy = prefix(RAW).len() + 2 + 61;
            packed[first_copy + 1..first_copy + 3].copy_from_slice(&offset.to_le_bytes());
            assert!(integers(&file(&packed)).is_err());
        }
        let mut short_copy = zero_copies(2, 1);
        short_copy.pop();
        assert!(integers(&file(&short_copy)).is_err());
        let mut trailing = valid;
        trailing.extend_from_slice(&[0, 0]);
        assert!(integers(&file(&trailing)).is_err());
    }
}
