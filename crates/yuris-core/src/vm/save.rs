use std::collections::HashMap;
use std::io;

use super::native::Operands;
use super::value::{Bytes, Place, Selection, Value};
use super::{Fault, Host, Program, State, storage};

mod compress;
mod format;
mod group;
mod image;
mod memory;
use format::{Record, decode_record, memory_file, merge_file, pack, unpack, value_codec};
pub use image::SavedImage;

const MAX_DATA: usize = 40_000_000;

pub(super) enum Outcome {
    Unhandled,
    Continue,
    Yield,
}

/// Save files belong to a writable host store, separately from game assets.
pub trait SaveStorage {
    /// Return the complete file, or None when it does not exist.
    fn read(&mut self, name: &[u8], limit: usize) -> io::Result<Option<Vec<u8>>>;
    /// Replace the file only after all bytes have been written successfully.
    fn write(&mut self, name: &[u8], bytes: &[u8]) -> io::Result<()>;
}

#[derive(Default)]
pub(super) struct Saves {
    staged: HashMap<u32, Record>,
    memory: memory::Bank,
}

impl Saves {
    fn stage(&mut self, dno: u32, record: Record) -> Result<(), Fault> {
        self.staged
            .iter()
            .filter(|&(&number, _)| number != dno)
            .try_fold(record.payload.len() + 16, |size, (_, record)| {
                size.checked_add(record.payload.len() + 16)
            })
            .filter(|&size| size <= format::MAX_FILE)
            .ok_or(Fault::Invalid("save staging byte limit"))?;
        if !self.staged.contains_key(&dno) {
            self.staged.try_reserve(1).map_err(Fault::Allocation)?;
        }
        self.staged.insert(dno, record);
        Ok(())
    }

    fn flush(
        &mut self,
        store: &mut dyn SaveStorage,
        name: &[u8],
        version: u32,
    ) -> Result<(), Fault> {
        let existing = store.read(name, format::MAX_FILE).map_err(Fault::Host)?;
        let bytes = merge_file(existing.as_deref(), version, &self.staged)?;
        store.write(name, &bytes).map_err(Fault::Host)?;
        self.staged.clear();
        Ok(())
    }
}

pub(super) fn execute<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<Outcome, Fault> {
    if host.save_storage().is_none() {
        return Ok(Outcome::Unhandled);
    }
    let version = input.script.header.version;
    if input.command.name == b"SAVEEND" {
        state.saves.staged.clear();
        return Ok(Outcome::Continue);
    }
    let group_load = group::load_arguments(program, state, input)?;
    let image = image::target(program, state, input, host)?;
    if image.is_some() && input.command.name == b"SAVE" && input.argument(b"SET").is_some() {
        let place = input.place(program, state, b"SET")?;
        let variable = program.variable_mut(state, input.id, place.slot)?;
        if place.selection != Selection::Array {
            storage::cell(variable.sizes(), &place)?;
        }
    }
    let memory = memory_number(program, state, input)?;
    if input.command.name == b"SAVE" && memory == Some(99999) {
        // FILE is validated first, but packing returns before DNO or G_* staging.
        file_name(program, state, input)?;
        let record = state.saves.memory.pack()?;
        state.saves.stage(1024, record)?;
        return Ok(Outcome::Continue);
    }
    let group = if group_load {
        None
    } else {
        group::selection(input)?
    };
    if image.is_some() && group.is_some() && input.argument(b"DNO").is_some() {
        return Err(Fault::Unsupported("combined image and group save"));
    }
    if input.command.name == b"LOAD" {
        return load(
            program,
            state,
            input,
            memory,
            image.as_deref(),
            group_load,
            host,
        );
    }

    // Resolve a FILE operand before changing the staging window.
    let file = file_name(program, state, input)?;
    if memory.is_none() && input.argument(b"MEM").is_some() && file.is_none() {
        return Err(Fault::Invalid("missing save filename"));
    }
    if input.argument(b"DNO").is_some() {
        let dno = record_number(program, state, input)?;
        if dno == 1024 && matches!(version, 481 | 555) {
            return Err(Fault::Unsupported("reserved memory bundle record"));
        }
        // 247 replaces the staged record. The later handlers report 102170.
        if version != 247 && state.saves.staged.contains_key(&dno) {
            return Err(Fault::Invalid("duplicate staged save record"));
        }
        let record = if let Some(name) = &image {
            image::encode(version, &host.capture_image(name).map_err(Fault::Host)?)?
        } else if let Some(selected) = group {
            group::encode(state, version, selected)?
        } else {
            let place = input.place(program, state, b"SET")?;
            let raw = encode(program, state, input.id, version, &place)?;
            let raw_length = raw.len() as u32;
            let payload = if version == 247 {
                raw
            } else {
                pack(&raw, value_codec(version)?)?
            };
            Record {
                kind: 0,
                aux: 1,
                variable: if matches!(version, 481 | 555) {
                    place.slot
                } else {
                    0
                },
                raw_length,
                payload,
            }
        };
        state.saves.stage(dno, record)?;
    }
    if let Some(slot) = memory {
        let bytes = memory_file(version, &state.saves.staged)?;
        state.saves.memory.replace(slot, bytes)?;
        state.saves.staged.clear();
    } else if let Some(name) = file {
        let store = host
            .save_storage()
            .ok_or(Fault::Unsupported("save storage"))?;
        state.saves.flush(store, &name, version)?;
    }
    Ok(Outcome::Continue)
}

fn load<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    memory: Option<usize>,
    image: Option<&[u8]>,
    group_load: bool,
    host: &mut impl Host,
) -> Result<Outcome, Fault> {
    let version = input.script.header.version;
    let dno = record_number(program, state, input)?;
    let record = if let Some(slot) = memory {
        let bytes = state
            .saves
            .memory
            .get(slot)
            .ok_or(Fault::Invalid("empty save memory slot"))?;
        decode_record(bytes, version, dno)?
    } else {
        // Every original LOAD measures an absent FILE string through a null
        // pointer and crashes (Erewhon 0x4470b0, Drapri 0x444654). The VM
        // skips the command.
        let Some(name) = file_name(program, state, input)? else {
            return Ok(Outcome::Continue);
        };
        let store = host
            .save_storage()
            .ok_or(Fault::Unsupported("save storage"))?;
        let bytes = store
            .read(&name, format::MAX_FILE)
            .map_err(Fault::Host)?
            .ok_or(Fault::Invalid("missing save file"))?;
        decode_record(&bytes, version, dno)?
    };
    let Some(record) = record else {
        if group_load {
            return Err(Fault::Unsupported(
                "group load flags without a group record",
            ));
        }
        return Ok(Outcome::Continue);
    };
    if group_load && (record.kind != 2 || memory.is_none() && dno == 1024) {
        return Err(Fault::Unsupported(
            "group load flags for a non-group record",
        ));
    }
    if memory.is_none() && dno == 1024 && matches!(version, 481 | 555) {
        state.saves.memory.restore(&record)?;
        return Ok(Outcome::Continue);
    }
    if record.kind == 1 {
        let name = image.ok_or(Fault::Invalid("image load requires ID"))?;
        let pixels = image::decode(version, record)?;
        host.restore_image(name, pixels).map_err(Fault::Host)?;
        return Ok(Outcome::Continue);
    }
    if record.kind == 2 {
        group::apply(state, version, record)?;
        return Ok(Outcome::Yield);
    }
    if record.kind != 0 {
        return Err(Fault::Unsupported("non-value save record"));
    }
    if image.is_some() {
        return Err(Fault::Invalid("image load selected a value record"));
    }
    let raw = if version == 247 {
        record.payload
    } else {
        unpack(
            &record.payload,
            record.raw_length as usize,
            value_codec(version)?,
        )?
    };
    let values = SavedValue::read(&raw, version)?;
    let destination = input.place(program, state, b"LET")?;
    values.apply(
        program.variable_mut(state, input.id, destination.slot)?,
        &destination,
    )?;
    Ok(Outcome::Continue)
}

fn record_number(
    program: &Program<'_>,
    state: &State<'_>,
    input: &Operands<'_, '_>,
) -> Result<u32, Fault> {
    let value = input.int(program, state, b"DNO", 0)?;
    let version = input.script.header.version;
    let value = if matches!(version, 481 | 555) {
        i64::from(value as i32)
    } else {
        value
    };
    let valid = if version == 247 { 0..=8191 } else { 1..=1024 };
    if !valid.contains(&value) {
        return Err(Fault::Invalid("save record number"));
    }
    Ok(value as u32)
}

fn memory_number(
    program: &Program<'_>,
    state: &State<'_>,
    input: &Operands<'_, '_>,
) -> Result<Option<usize>, Fault> {
    if input.argument(b"MEM").is_none() {
        return Ok(None);
    }
    if !matches!(input.script.header.version, 481 | 555) {
        return Err(Fault::Unsupported("memory saves in this script version"));
    }
    let value = input.int(program, state, b"MEM", 0)? as i32;
    if value == -1 {
        return Ok(None);
    }
    if (0..memory::SLOTS as i32).contains(&value) || value == 99999 && input.command.name == b"SAVE"
    {
        Ok(Some(value as usize))
    } else {
        Err(Fault::Invalid("save memory slot"))
    }
}

fn file_name(
    program: &Program<'_>,
    state: &State<'_>,
    input: &Operands<'_, '_>,
) -> Result<Option<Vec<u8>>, Fault> {
    if input.argument(b"FILE").is_none() {
        return Ok(None);
    }
    let value = input.value(program, state, b"FILE")?.string()?;
    let bytes = value.get();
    let bytes = &bytes[..bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len())];
    if bytes.is_empty() || bytes.len() > 32 {
        return Err(Fault::Invalid("save filename length"));
    }
    let mut name = Vec::new();
    name.try_reserve_exact(bytes.len() + 3)
        .map_err(Fault::Allocation)?;
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if super::native::lead(byte) {
            let pair = bytes
                .get(index..index + 2)
                .ok_or(Fault::Invalid("save filename encoding"))?;
            name.extend_from_slice(pair);
            index += 2;
        } else {
            if byte < 32
                || matches!(
                    byte,
                    b'/' | b'\\' | b':' | b'<' | b'>' | b'"' | b'|' | b'?' | b'*'
                )
            {
                return Err(Fault::Invalid("save filename"));
            }
            name.push(byte.to_ascii_lowercase());
            index += 1;
        }
    }
    if !name.ends_with(b".sd") {
        name.extend_from_slice(b".sd");
    }
    Ok(Some(name))
}

fn append(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Fault> {
    if output
        .len()
        .checked_add(bytes.len())
        .is_none_or(|length| length > MAX_DATA + 44)
    {
        return Err(Fault::Invalid("saved value byte limit"));
    }
    output
        .try_reserve_exact(bytes.len())
        .map_err(Fault::Allocation)?;
    output.extend_from_slice(bytes);
    Ok(())
}

fn kind(value: &Value<'_>) -> u32 {
    match value {
        Value::Integer(_) => 1,
        Value::Float(_) => 2,
        Value::String(_) => 3,
    }
}

fn encode<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    script: u32,
    version: u32,
    place: &Place,
) -> Result<Vec<u8>, Fault> {
    if place.selection != Selection::Array {
        let value = program.read(state, script, place)?;
        return encode_values(&[], 1, version, |_| &value);
    }
    let variable = program.variable_mut(state, script, place.slot)?;
    encode_values(variable.sizes(), variable.flat_len(), version, |index| {
        variable.flat_value(index)
    })
}

fn encode_values<'a>(
    dims: &[u32],
    count: usize,
    version: u32,
    value: impl Fn(usize) -> &'a Value<'a>,
) -> Result<Vec<u8>, Fault> {
    if dims.len() > 8 {
        return Err(Fault::Invalid("saved value rank"));
    }
    let kind = kind(value(0));
    if count > MAX_DATA / if kind == 3 { 4 } else { 8 } {
        return Err(Fault::Invalid("saved value byte limit"));
    }
    let mut output = Vec::new();
    append(&mut output, &kind.to_le_bytes())?;
    append(&mut output, &(dims.len() as u32).to_le_bytes())?;
    for dimension in dims {
        append(&mut output, &dimension.to_le_bytes())?;
    }
    let length_at = output.len();
    append(&mut output, &0u32.to_le_bytes())?;
    for index in 0..count {
        match value(index) {
            Value::Integer(value) => append(&mut output, &value.to_le_bytes())?,
            Value::Float(value) => append(&mut output, &value.to_bits().to_le_bytes())?,
            Value::String(value) => {
                let bytes = value.get();
                let length = bytes
                    .iter()
                    .position(|&byte| byte == 0)
                    .unwrap_or(bytes.len());
                if matches!(version, 481 | 555) && length > 4096 {
                    return Err(Fault::Unsupported(
                        "save string exceeds the native load limit",
                    ));
                }
                append(&mut output, &(length as u32).to_le_bytes())?;
                append(&mut output, &bytes[..length])?;
            }
        }
    }
    let length = output.len() - length_at - 4;
    if length > MAX_DATA {
        return Err(Fault::Invalid("saved value byte limit"));
    }
    output[length_at..length_at + 4].copy_from_slice(&(length as u32).to_le_bytes());
    Ok(output)
}

struct SavedValue {
    kind: u32,
    dimensions: Vec<u32>,
    values: Vec<Value<'static>>,
}

impl SavedValue {
    fn read(mut bytes: &[u8], version: u32) -> Result<Self, Fault> {
        let kind = take_word(&mut bytes)?;
        if !(1..=3).contains(&kind) {
            return Err(Fault::Invalid("saved value type"));
        }
        let rank = take_word(&mut bytes)? as usize;
        if rank > 8 {
            return Err(Fault::Invalid("saved value rank"));
        }
        let mut dimensions = Vec::new();
        dimensions
            .try_reserve_exact(rank)
            .map_err(Fault::Allocation)?;
        let mut count = 1usize;
        for _ in 0..rank {
            let dimension = take_word(&mut bytes)?;
            count = count
                .checked_mul(dimension as usize)
                .ok_or(Fault::Invalid("saved value dimensions"))?;
            dimensions.push(dimension);
        }
        let length = take_word(&mut bytes)? as usize;
        if length > MAX_DATA
            || length != bytes.len()
            || count > length / if kind == 3 { 4 } else { 8 }
        {
            return Err(Fault::Invalid("saved value data length"));
        }
        let mut values = Vec::new();
        values.try_reserve_exact(count).map_err(Fault::Allocation)?;
        for _ in 0..count {
            let value = match kind {
                1 | 2 => {
                    let raw = take(&mut bytes, 8)?;
                    let raw = u64::from_le_bytes(
                        raw.try_into().map_err(|_| Fault::Invalid("saved number"))?,
                    );
                    if kind == 1 {
                        Value::Integer(raw as i64)
                    } else {
                        Value::Float(f64::from_bits(raw))
                    }
                }
                _ => {
                    let length = take_word(&mut bytes)? as usize;
                    if matches!(version, 481 | 555) && length > 4096 {
                        return Err(Fault::Invalid("saved string length"));
                    }
                    let source = take(&mut bytes, length)?;
                    let length = source
                        .iter()
                        .position(|&byte| byte == 0)
                        .unwrap_or(source.len());
                    let mut text = Vec::new();
                    text.try_reserve_exact(length).map_err(Fault::Allocation)?;
                    text.extend_from_slice(&source[..length]);
                    Value::String(Bytes::owned(text)?)
                }
            };
            values.push(value);
        }
        if !bytes.is_empty() {
            return Err(Fault::Invalid("saved value trailing data"));
        }
        Ok(Self {
            kind,
            dimensions,
            values,
        })
    }

    fn validate(&self, target: &super::Variable<'_>, place: &Place) -> Result<usize, Fault> {
        if self.kind != kind(target.flat_value(0)) {
            return Err(Fault::Invalid("saved value target type"));
        }
        let whole = place.selection == Selection::Array;
        if whole && self.dimensions != target.sizes() || !whole && !self.dimensions.is_empty() {
            return Err(Fault::Invalid("saved value target dimensions"));
        }
        let selected = if whole {
            0
        } else {
            storage::cell(target.sizes(), place)?
        };
        // Native string restoration starts at flat zero, including a cell LET.
        let first = if self.kind == 3 { 0 } else { selected };
        if first
            .checked_add(self.values.len())
            .is_none_or(|end| end > target.flat_len())
        {
            return Err(Fault::Invalid("saved value target range"));
        }
        Ok(first)
    }

    fn apply<'a>(self, target: &mut super::Variable<'a>, place: &Place) -> Result<(), Fault> {
        let first = self.validate(target, place)?;
        target.reserve_cells(self.values.len())?;
        for (index, value) in self.values.into_iter().enumerate() {
            target.write_flat(first + index, value)?;
        }
        Ok(())
    }
}

fn take<'a>(bytes: &mut &'a [u8], length: usize) -> Result<&'a [u8], Fault> {
    let value = bytes
        .get(..length)
        .ok_or(Fault::Invalid("truncated saved value"))?;
    *bytes = &bytes[length..];
    Ok(value)
}

fn take_word(bytes: &mut &[u8]) -> Result<u32, Fault> {
    let word = take(bytes, 4)?;
    Ok(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

#[cfg(test)]
mod tests {
    use super::super::Variable;
    use super::*;

    fn place(selection: Selection) -> Place {
        Place {
            prefix: b'@',
            slot: 1000,
            selection,
        }
    }

    #[test]
    fn float_arrays_preserve_every_stored_bit() {
        let bits = [
            0x8000_0000_0000_0000,
            1,
            0x7ff0_0000_0000_0000,
            0x7ff8_0123_4567_89ab,
            0xffef_ffff_ffff_ffff,
        ];
        let values: Vec<_> = bits
            .iter()
            .map(|&bits| Value::Float(f64::from_bits(bits)))
            .collect();
        let raw = encode_values(&[5], 5, 555, |index| &values[index]).unwrap();
        assert_eq!(
            &raw[..16],
            &[2u32, 1, 5, 40]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            &raw[16..],
            &bits
                .into_iter()
                .flat_map(u64::to_le_bytes)
                .collect::<Vec<_>>()
        );
        let mut target = Variable::new(&[5], Value::Float(0.0)).unwrap();
        SavedValue::read(&raw, 555)
            .unwrap()
            .apply(&mut target, &place(Selection::Array))
            .unwrap();
        for (index, expected) in bits.into_iter().enumerate() {
            let Value::Float(value) = target.flat_value(index) else {
                panic!("float target changed type")
            };
            assert_eq!(value.to_bits(), expected, "cell {index}");
        }
    }

    #[test]
    fn numeric_cell_loads_keep_the_selected_offset_and_full_integer_width() {
        let value = Value::Integer(i64::MIN + 3);
        let raw = encode_values(&[], 1, 247, |_| &value).unwrap();
        assert_eq!(&raw[12..], &(i64::MIN + 3).to_le_bytes());
        let mut target = Variable::new(&[2, 3], Value::Integer(17)).unwrap();
        SavedValue::read(&raw, 247)
            .unwrap()
            .apply(&mut target, &place(Selection::Cell([1, 2].into())))
            .unwrap();
        for index in 0..5 {
            assert_eq!(target.flat_value(index), &Value::Integer(17));
        }
        assert_eq!(target.flat_value(5), &value);
    }

    #[test]
    fn invalid_loads_do_not_change_any_target_cell() {
        let values = [Value::Integer(23), Value::Integer(41)];
        let raw = encode_values(&[2], 2, 555, |index| &values[index]).unwrap();
        let mut target = Variable::new(&[3], Value::Integer(17)).unwrap();
        assert!(
            SavedValue::read(&raw, 555)
                .unwrap()
                .apply(&mut target, &place(Selection::Array))
                .is_err()
        );
        assert!(SavedValue::read(&raw[..raw.len() - 1], 555).is_err());
        let wrong_type = Value::String(Bytes::Borrowed(b"text"));
        let raw = encode_values(&[], 1, 555, |_| &wrong_type).unwrap();
        assert!(
            SavedValue::read(&raw, 555)
                .unwrap()
                .apply(&mut target, &place(Selection::Cell([0].into())))
                .is_err()
        );
        for index in 0..3 {
            assert_eq!(target.flat_value(index), &Value::Integer(17));
        }
        let mut strings = Variable::new(&[2], Value::String(Bytes::Borrowed(b"previous"))).unwrap();
        assert!(
            SavedValue::read(&raw, 555)
                .unwrap()
                .apply(&mut strings, &place(Selection::Cell([2].into())))
                .is_err()
        );
        assert_eq!(
            strings.flat_value(0),
            &Value::String(Bytes::Borrowed(b"previous"))
        );
    }

    #[test]
    fn strings_use_native_nul_and_length_boundaries() {
        let bytes = [0x83, 0x5c, 0, b'x'];
        let value = Value::String(Bytes::Borrowed(&bytes));
        let raw = encode_values(&[], 1, 555, |_| &value).unwrap();
        assert_eq!(&raw[12..], &[2, 0, 0, 0, 0x83, 0x5c]);
        for length in [4096, 4097] {
            let text = vec![b'x'; length];
            let value = Value::String(Bytes::Borrowed(&text));
            for version in [247, 290, 500, 481, 555] {
                assert_eq!(
                    encode_values(&[], 1, version, |_| &value).is_ok(),
                    length == 4096 || !matches!(version, 481 | 555)
                );
            }
        }
    }

    #[test]
    fn failed_file_updates_keep_the_staging_window() {
        struct Store {
            data: Option<Vec<u8>>,
            fail_read: bool,
            fail_write: bool,
        }
        impl SaveStorage for Store {
            fn read(&mut self, _: &[u8], _: usize) -> io::Result<Option<Vec<u8>>> {
                if self.fail_read {
                    Err(io::Error::other("read failed"))
                } else {
                    Ok(self.data.clone())
                }
            }
            fn write(&mut self, _: &[u8], bytes: &[u8]) -> io::Result<()> {
                if self.fail_write {
                    return Err(io::Error::other("write failed"));
                }
                self.data = Some(bytes.to_vec());
                Ok(())
            }
        }
        let value = Value::Integer(17);
        let raw = encode_values(&[], 1, 555, |_| &value).unwrap();
        let record = Record {
            kind: 0,
            aux: 1,
            variable: 1000,
            raw_length: raw.len() as u32,
            payload: pack(&raw, value_codec(555).unwrap()).unwrap(),
        };
        let mut saves = Saves {
            staged: HashMap::from([(1, record)]),
            ..Saves::default()
        };
        let mut store = Store {
            data: None,
            fail_read: true,
            fail_write: false,
        };
        assert!(saves.flush(&mut store, b"test.sd", 555).is_err());
        assert_eq!(saves.staged.len(), 1);
        store.fail_read = false;
        store.fail_write = true;
        assert!(saves.flush(&mut store, b"test.sd", 555).is_err());
        assert!(store.data.is_none());
        assert_eq!(saves.staged.len(), 1);
        store.fail_write = false;
        store.data = Some(b"unknown container".to_vec());
        assert!(saves.flush(&mut store, b"test.sd", 555).is_err());
        assert_eq!(store.data.as_deref().unwrap(), b"unknown container");
        assert_eq!(saves.staged.len(), 1);
        store.data = None;
        saves.flush(&mut store, b"test.sd", 555).unwrap();
        assert!(saves.staged.is_empty());
        let loaded = decode_record(store.data.as_deref().unwrap(), 555, 1)
            .unwrap()
            .unwrap();
        assert_eq!(
            unpack(
                &loaded.payload,
                loaded.raw_length as usize,
                value_codec(555).unwrap()
            )
            .unwrap(),
            raw
        );
    }
}
