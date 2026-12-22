use std::collections::HashMap;
use std::io::Cursor;

use super::{Fault, compress};

pub(super) const MAX_FILE: usize = 64 * 1024 * 1024;
const INDEX_END: usize = 0x1010;
const INDEX_SLOTS: usize = 1024;
const LEGACY_SLOTS: usize = 8192;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Record {
    pub kind: u32,
    pub aux: u8,
    pub variable: u16,
    pub raw_length: u32,
    pub payload: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Codec {
    Zlib,
    Snappy,
}

pub(super) fn value_codec(version: u32) -> Result<Codec, Fault> {
    match version {
        290 | 500 => Ok(Codec::Zlib),
        481 | 555 => Ok(Codec::Snappy),
        247 => Err(Fault::Unsupported("uncompressed 247 save values")),
        _ => Err(Fault::Unsupported("save version")),
    }
}

fn format(version: u32) -> Result<u32, Fault> {
    match version {
        247 => Ok(0xf7),
        290 | 500 => Ok(0xc0),
        481 => Ok(0x1e1),
        555 => Ok(0x1e0),
        _ => Err(Fault::Unsupported("save version")),
    }
}

fn range(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8], Fault> {
    let end = offset
        .checked_add(length)
        .ok_or(Fault::Invalid("save byte range overflow"))?;
    bytes
        .get(offset..end)
        .ok_or(Fault::Invalid("truncated save data"))
}

fn word(bytes: &[u8], offset: usize) -> Result<u32, Fault> {
    let bytes = range(bytes, offset, 4)?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn size(value: u32) -> Result<usize, Fault> {
    let value = usize::try_from(value).map_err(|_| Fault::Invalid("save size overflow"))?;
    if value > MAX_FILE {
        return Err(Fault::Invalid("save size exceeds 64 MiB"));
    }
    Ok(value)
}

fn dno_valid(version: u32, dno: u32) -> bool {
    if version == 247 {
        dno < LEGACY_SLOTS as u32
    } else {
        (1..=INDEX_SLOTS as u32).contains(&dno)
    }
}

fn header(bytes: &[u8], version: u32) -> Result<usize, Fault> {
    let expected = format(version)?;
    let start = if version == 247 { 16 } else { INDEX_END };
    if bytes.len() > MAX_FILE || bytes.len() < start {
        return Err(Fault::Invalid("save file size"));
    }
    if bytes.get(..4) != Some(b"YSSD") || word(bytes, 4)? != expected {
        return Err(Fault::Invalid("save file header"));
    }
    let count = size(word(bytes, 8)?)?;
    let slots = if version == 247 {
        LEGACY_SLOTS
    } else {
        INDEX_SLOTS
    };
    if count > slots || (version != 247 && word(bytes, 12)? != INDEX_SLOTS as u32) {
        return Err(Fault::Invalid("save record table"));
    }
    Ok(count)
}

struct Entry<'a> {
    start: usize,
    dno: u32,
    kind: u32,
    aux: u8,
    variable: u16,
    raw_length: u32,
    payload: &'a [u8],
    bytes: &'a [u8],
}

fn legacy_value_length(bytes: &[u8]) -> Result<usize, Fault> {
    if !(1..=3).contains(&word(bytes, 0)?) {
        return Err(Fault::Unsupported("247 save value type"));
    }
    let rank = word(bytes, 4)?;
    if rank > 8 {
        return Err(Fault::Invalid("save value rank"));
    }
    let length_at = 8 + rank as usize * 4;
    let length = size(word(bytes, length_at)?)?;
    let total = length_at
        .checked_add(4)
        .and_then(|header| header.checked_add(length))
        .ok_or(Fault::Invalid("save value length overflow"))?;
    range(bytes, 0, total)?;
    Ok(total)
}

/// The length of a 247 record's body, which the file does not store.
fn legacy_length(kind: u32, body: &[u8]) -> Result<usize, Fault> {
    match kind {
        0 => legacy_value_length(body),
        // An image stores the lengths of its object header and its pixels.
        1 => {
            let object = size(word(body, 0)?)?;
            let pixels = size(word(body, 4)?)?;
            8usize
                .checked_add(object)
                .and_then(|length| length.checked_add(pixels))
                .ok_or(Fault::Invalid("247 image record length"))
        }
        _ => Err(Fault::Unsupported("247 save record kind")),
    }
}

fn entry(bytes: &[u8], start: usize, version: u32) -> Result<Entry<'_>, Fault> {
    let dno = word(bytes, start)?;
    if !dno_valid(version, dno) {
        return Err(Fault::Invalid("save DNO"));
    }
    if version == 247 {
        let kind = word(bytes, start + 4)?;
        let payload_at = start + 8;
        let tail = bytes
            .get(payload_at..)
            .ok_or(Fault::Invalid("truncated save record"))?;
        let length = legacy_length(kind, tail)?;
        let payload = range(bytes, payload_at, length)?;
        let record = range(bytes, start, 8 + length)?;
        return Ok(Entry {
            start,
            dno,
            kind,
            aux: 0,
            variable: 0,
            raw_length: length as u32,
            payload,
            bytes: record,
        });
    }
    if start < INDEX_END {
        return Err(Fault::Invalid("save record overlaps the index"));
    }
    let fields = range(bytes, start, 16)?;
    let length = size(word(fields, 8)?)?;
    let raw_length = word(fields, 12)?;
    if fields[4] == 0 {
        size(raw_length)?;
    }
    let payload = range(bytes, start + 16, length)?;
    Ok(Entry {
        start,
        dno,
        kind: u32::from(fields[4]),
        aux: fields[5],
        variable: u16::from_le_bytes([fields[6], fields[7]]),
        raw_length,
        payload,
        bytes: range(bytes, start, 16 + length)?,
    })
}

pub(super) fn decode_record(bytes: &[u8], version: u32, dno: u32) -> Result<Option<Record>, Fault> {
    let count = header(bytes, version)?;
    if !dno_valid(version, dno) {
        return Err(Fault::Invalid("save DNO"));
    }
    let found = if version == 247 {
        let mut cursor = 16;
        let mut found = None;
        for _ in 0..count {
            let record = entry(bytes, cursor, version)?;
            cursor += record.bytes.len();
            if record.dno == dno {
                found = Some(record);
                break;
            }
        }
        found
    } else {
        let offset = size(word(bytes, 12 + dno as usize * 4)?)?;
        if offset == 0 {
            return Ok(None);
        }
        let record = entry(bytes, offset, version)?;
        if record.dno != dno {
            return Err(Fault::Invalid("save index DNO mismatch"));
        }
        Some(record)
    };
    found
        .map(|entry| {
            let mut payload = Vec::new();
            payload
                .try_reserve_exact(entry.payload.len())
                .map_err(Fault::Allocation)?;
            payload.extend_from_slice(entry.payload);
            Ok(Record {
                kind: entry.kind,
                aux: entry.aux,
                variable: entry.variable,
                raw_length: entry.raw_length,
                payload,
            })
        })
        .transpose()
}

fn existing_entries(bytes: &[u8], version: u32) -> Result<Vec<Entry<'_>>, Fault> {
    let count = header(bytes, version)?;
    let mut cursor = if version == 247 { 16 } else { INDEX_END };
    if count > (bytes.len() - cursor) / 16 {
        return Err(Fault::Invalid("save record count exceeds file size"));
    }
    let mut result = Vec::new();
    result.try_reserve_exact(count).map_err(Fault::Allocation)?;
    let mut offsets = [0usize; INDEX_SLOTS];
    while cursor < bytes.len() {
        if result.len() == count {
            return Err(Fault::Invalid("save has uncounted records"));
        }
        let record = entry(bytes, cursor, version)?;
        if version != 247 {
            let slot = record.dno as usize - 1;
            if offsets[slot] != 0 {
                return Err(Fault::Invalid("duplicate save DNO"));
            }
            offsets[slot] = record.start;
        }
        cursor += record.bytes.len();
        result.push(record);
    }
    if result.len() != count {
        return Err(Fault::Invalid("truncated save record list"));
    }
    if version != 247 {
        for (index, offset) in offsets.into_iter().enumerate() {
            // The 290 writer leaves unused stack index entries untouched.
            if version == 290 && offset == 0 {
                continue;
            }
            if word(bytes, 16 + index * 4)? as usize != offset {
                return Err(Fault::Invalid("save index does not match its records"));
            }
        }
    }
    Ok(result)
}

fn staged_length(version: u32, dno: u32, record: &Record) -> Result<usize, Fault> {
    if !dno_valid(version, dno) || record.payload.len() > MAX_FILE {
        return Err(Fault::Invalid("staged save record"));
    }
    size(record.raw_length)?;
    let overhead = if version == 247 {
        if legacy_length(record.kind, &record.payload)? != record.payload.len()
            || record.raw_length as usize != record.payload.len()
        {
            return Err(Fault::Invalid("247 staged record length"));
        }
        8
    } else {
        if record.kind > u8::MAX as u32 {
            return Err(Fault::Invalid("staged save record kind"));
        }
        16
    };
    record
        .payload
        .len()
        .checked_add(overhead)
        .filter(|&n| n <= MAX_FILE)
        .ok_or(Fault::Invalid("staged save record size"))
}

fn add_length(total: &mut usize, length: usize) -> Result<(), Fault> {
    *total = total
        .checked_add(length)
        .filter(|&n| n <= MAX_FILE)
        .ok_or(Fault::Invalid("save file exceeds 64 MiB"))?;
    Ok(())
}

fn append_record(output: &mut Vec<u8>, version: u32, dno: u32, record: &Record) {
    output.extend_from_slice(&dno.to_le_bytes());
    if version == 247 {
        output.extend_from_slice(&record.kind.to_le_bytes());
    } else {
        output.extend_from_slice(&[record.kind as u8, record.aux]);
        output.extend_from_slice(&record.variable.to_le_bytes());
        output.extend_from_slice(&(record.payload.len() as u32).to_le_bytes());
        output.extend_from_slice(&record.raw_length.to_le_bytes());
    }
    output.extend_from_slice(&record.payload);
}

pub(super) fn merge_file(
    existing: Option<&[u8]>,
    version: u32,
    staged: &HashMap<u32, Record>,
) -> Result<Vec<u8>, Fault> {
    write_file(existing, version, staged, u32::MAX)
}

pub(super) fn memory_file(version: u32, staged: &HashMap<u32, Record>) -> Result<Vec<u8>, Fault> {
    write_file(None, version, staged, 1022)
}

fn write_file(
    existing: Option<&[u8]>,
    version: u32,
    staged: &HashMap<u32, Record>,
    last_dno: u32,
) -> Result<Vec<u8>, Fault> {
    let format = format(version)?;
    let entries = existing
        .map(|bytes| existing_entries(bytes, version))
        .transpose()?
        .unwrap_or_default();
    let mut keys = Vec::new();
    if staged.len()
        > if version == 247 {
            LEGACY_SLOTS
        } else {
            INDEX_SLOTS
        }
    {
        return Err(Fault::Invalid("too many staged save records"));
    }
    keys.try_reserve_exact(staged.len())
        .map_err(Fault::Allocation)?;
    for (&dno, record) in staged {
        if dno > last_dno {
            continue;
        }
        staged_length(version, dno, record)?;
        keys.push(dno);
    }
    keys.sort_unstable();
    let start = if version == 247 { 16 } else { INDEX_END };
    let mut total = start;
    let mut count = entries.len();
    let mut consumed = [false; LEGACY_SLOTS];
    for entry in &entries {
        let length = if let Some(record) = staged.get(&entry.dno)
            && !consumed[entry.dno as usize]
        {
            consumed[entry.dno as usize] = true;
            staged_length(version, entry.dno, record)?
        } else {
            entry.bytes.len()
        };
        add_length(&mut total, length)?;
    }
    for &dno in &keys {
        if !consumed[dno as usize] {
            add_length(&mut total, staged_length(version, dno, &staged[&dno])?)?;
            count += 1;
        }
    }
    if count
        > if version == 247 {
            LEGACY_SLOTS
        } else {
            INDEX_SLOTS
        }
    {
        return Err(Fault::Invalid("too many save records"));
    }
    let mut output = Vec::new();
    output.try_reserve_exact(total).map_err(Fault::Allocation)?;
    output.resize(start, 0);
    output[..4].copy_from_slice(b"YSSD");
    output[4..8].copy_from_slice(&format.to_le_bytes());
    output[8..12].copy_from_slice(&(count as u32).to_le_bytes());
    if version == 247 {
        if let Some(bytes) = existing {
            output[12..16].copy_from_slice(&bytes[12..16]);
        }
    } else {
        output[12..16].copy_from_slice(&(INDEX_SLOTS as u32).to_le_bytes());
    }
    consumed.fill(false);
    for entry in entries {
        if version != 247 {
            let offset = output.len() as u32;
            let at = 12 + entry.dno as usize * 4;
            output[at..at + 4].copy_from_slice(&offset.to_le_bytes());
        }
        if let Some(record) = staged.get(&entry.dno)
            && !consumed[entry.dno as usize]
        {
            append_record(&mut output, version, entry.dno, record);
            consumed[entry.dno as usize] = true;
        } else {
            output.extend_from_slice(entry.bytes);
        }
    }
    for dno in keys {
        if !consumed[dno as usize] {
            if version != 247 {
                let offset = output.len() as u32;
                let at = 12 + dno as usize * 4;
                output[at..at + 4].copy_from_slice(&offset.to_le_bytes());
            }
            append_record(&mut output, version, dno, &staged[&dno]);
        }
    }
    Ok(output)
}

fn take<'a>(input: &mut &'a [u8], length: usize) -> Result<&'a [u8], Fault> {
    let bytes = range(input, 0, length)?;
    *input = &input[length..];
    Ok(bytes)
}

fn little(input: &mut &[u8], width: usize) -> Result<usize, Fault> {
    let mut value = 0u32;
    for (index, &byte) in take(input, width)?.iter().enumerate() {
        value |= u32::from(byte) << (index * 8);
    }
    usize::try_from(value).map_err(|_| Fault::Invalid("Snappy field overflow"))
}

pub(super) fn unpack(input: &[u8], expected: usize, codec: Codec) -> Result<Vec<u8>, Fault> {
    if input.len() > MAX_FILE || expected > MAX_FILE {
        return Err(Fault::Invalid("save codec size exceeds 64 MiB"));
    }
    if codec == Codec::Zlib {
        let mut output = Vec::new();
        output
            .try_reserve_exact(expected)
            .map_err(Fault::Allocation)?;
        let mut input = Cursor::new(input);
        crate::zlib::inflate(&mut input, &mut output, expected as u32)
            .map_err(|_| Fault::Invalid("save zlib stream"))?;
        if input.position() != input.get_ref().len() as u64 {
            return Err(Fault::Invalid("trailing save zlib bytes"));
        }
        return Ok(output);
    }
    let mut input = input;
    let mut decoded = 0u32;
    for index in 0..5 {
        let byte = take(&mut input, 1)?[0];
        if index == 4 && byte >= 16 {
            return Err(Fault::Invalid("Snappy length prefix overflow"));
        }
        decoded |= u32::from(byte & 127) << (index * 7);
        if byte & 128 == 0 {
            break;
        }
    }
    if decoded as usize != expected || expected > input.len().saturating_mul(64) {
        return Err(Fault::Invalid("Snappy decoded length"));
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(expected)
        .map_err(Fault::Allocation)?;
    while !input.is_empty() {
        let tag = take(&mut input, 1)?[0];
        let kind = tag & 3;
        let (length, offset) = match kind {
            0 => {
                let code = usize::from(tag >> 2);
                let length = if code < 60 {
                    code + 1
                } else {
                    little(&mut input, code - 59)?
                        .checked_add(1)
                        .ok_or(Fault::Invalid("Snappy literal length overflow"))?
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
        if length > expected - output.len() {
            return Err(Fault::Invalid("Snappy tag exceeds decoded size"));
        }
        if kind == 0 {
            output.extend_from_slice(take(&mut input, length)?);
        } else {
            if offset == 0 || offset > output.len() {
                return Err(Fault::Invalid("Snappy copy offset"));
            }
            for _ in 0..length {
                output.push(output[output.len() - offset]);
            }
        }
    }
    if output.len() != expected {
        return Err(Fault::Invalid("short Snappy output"));
    }
    Ok(output)
}

pub(super) fn pack(input: &[u8], codec: Codec) -> Result<Vec<u8>, Fault> {
    if input.len() > MAX_FILE {
        return Err(Fault::Invalid("save codec size exceeds 64 MiB"));
    }
    let overhead = match codec {
        Codec::Zlib => input.len().div_ceil(u16::MAX as usize).max(1) * 5 + 6,
        Codec::Snappy => {
            let length = input.len() as u32;
            let prefix = (u32::BITS - length.leading_zeros()).div_ceil(7).max(1) as usize;
            let literal = if length == 0 {
                0
            } else if length <= 60 {
                1
            } else {
                1 + (u32::BITS - (length - 1).leading_zeros()).div_ceil(8) as usize
            };
            prefix + literal
        }
    };
    let capacity = input
        .len()
        .checked_add(overhead)
        .filter(|&n| n <= MAX_FILE)
        .ok_or(Fault::Invalid("packed save exceeds 64 MiB"))?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(capacity)
        .map_err(Fault::Allocation)?;
    if codec == Codec::Snappy {
        let mut length = input.len() as u32;
        while length >= 128 {
            output.push((length as u8 & 127) | 128);
            length >>= 7;
        }
        output.push(length as u8);
        let start = output.len();
        compress::snappy(input, &mut output);
        if output.len() > capacity {
            output.truncate(start);
            compress::snappy_literal(input, &mut output);
        }
        return Ok(output);
    }
    output.extend_from_slice(&[0x78, 0x01]);
    let start = output.len();
    compress::deflate(input, &mut output);
    // Stored blocks keep incompressible input within the capacity.
    if output.len() + 4 > capacity {
        output.truncate(start);
        let mut blocks = input.chunks(u16::MAX as usize).peekable();
        while let Some(block) = blocks.next() {
            let count = block.len() as u16;
            output.push(u8::from(blocks.peek().is_none()));
            output.extend_from_slice(&count.to_le_bytes());
            output.extend_from_slice(&(!count).to_le_bytes());
            output.extend_from_slice(block);
        }
    }
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in input.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65_521;
        b %= 65_521;
    }
    output.extend_from_slice(&((b << 16) | a).to_be_bytes());
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(value: i64) -> Vec<u8> {
        [
            1u32.to_le_bytes().as_slice(),
            &0u32.to_le_bytes(),
            &8u32.to_le_bytes(),
            &value.to_le_bytes(),
        ]
        .concat()
    }

    fn record(version: u32, value: i64) -> Record {
        let raw = raw(value);
        Record {
            kind: 0,
            aux: 1,
            variable: 1173,
            raw_length: raw.len() as u32,
            payload: if version == 247 {
                raw
            } else {
                pack(&raw, value_codec(version).unwrap()).unwrap()
            },
        }
    }

    #[test]
    fn each_version_uses_its_container_and_value_codec() {
        for (version, container) in [(247, 247), (290, 192), (500, 192), (481, 481), (555, 480)] {
            let staged = HashMap::from([
                (1, record(version, i64::MIN + 5)),
                (3, record(version, 0x1234_5678_9abc_def0)),
            ]);
            let bytes = merge_file(None, version, &staged).unwrap();
            assert_eq!(word(&bytes, 4).unwrap(), container);
            assert_eq!(word(&bytes, 8).unwrap(), 2);
            for dno in [1, 3] {
                assert_eq!(
                    decode_record(&bytes, version, dno).unwrap().unwrap(),
                    if version == 247 {
                        Record {
                            aux: 0,
                            variable: 0,
                            ..staged[&dno].clone()
                        }
                    } else {
                        staged[&dno].clone()
                    }
                );
            }
            assert!(decode_record(&bytes, version, 2).unwrap().is_none());
        }
        assert!(value_codec(247).is_err());
        assert!(value_codec(499).is_err());
        assert!(merge_file(None, 499, &HashMap::new()).is_err());
    }

    #[test]
    fn replacement_preserves_unknown_bytes_order_and_auxiliary_fields() {
        let unknown = Record {
            kind: 231,
            aux: 207,
            variable: 0xabcd,
            raw_length: 1234,
            payload: vec![4, 7, 9, 11],
        };
        let old = merge_file(
            None,
            555,
            &HashMap::from([(2, unknown.clone()), (5, record(555, 5))]),
        )
        .unwrap();
        let preserved = old[INDEX_END..INDEX_END + 20].to_vec();
        let merged = merge_file(
            Some(&old),
            555,
            &HashMap::from([
                (5, record(555, 99)),
                (1, record(555, 1)),
                (3, record(555, 3)),
            ]),
        )
        .unwrap();
        assert_eq!(&merged[INDEX_END..INDEX_END + 20], preserved);
        let entries = existing_entries(&merged, 555).unwrap();
        assert_eq!(
            entries.iter().map(|entry| entry.dno).collect::<Vec<_>>(),
            [2, 5, 1, 3]
        );
        assert_eq!(decode_record(&merged, 555, 2).unwrap().unwrap(), unknown);
        assert_eq!(
            unpack(
                &decode_record(&merged, 555, 5).unwrap().unwrap().payload,
                20,
                Codec::Snappy
            )
            .unwrap(),
            raw(99)
        );
        for entry in entries {
            assert_eq!(
                word(&merged, 12 + entry.dno as usize * 4).unwrap() as usize,
                entry.start
            );
        }
    }

    #[test]
    fn appending_multiple_records_rebuilds_every_offset_with_the_dno_word() {
        let old = merge_file(None, 290, &HashMap::from([(1, record(290, 1))])).unwrap();
        let next = merge_file(
            Some(&old),
            290,
            &HashMap::from([(2, record(290, 2)), (3, record(290, 3))]),
        )
        .unwrap();
        let entries = existing_entries(&next, 290).unwrap();
        for pair in entries.windows(2) {
            assert_eq!(pair[1].start, pair[0].start + pair[0].bytes.len());
        }
        for dno in 1..=3 {
            assert!(decode_record(&next, 290, dno).unwrap().is_some());
        }
    }

    #[test]
    fn selected_reads_ignore_unrelated_index_damage_but_updates_refuse_it() {
        let mut old = merge_file(None, 555, &HashMap::from([(1, record(555, 1))])).unwrap();
        old[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_record(&old, 555, 1).unwrap().is_some());
        assert!(decode_record(&old, 555, 2).is_err());
        assert!(merge_file(Some(&old), 555, &HashMap::new()).is_err());
    }

    #[test]
    fn version_290_rewrites_ignore_unused_index_bytes() {
        let retained = record(290, 13);
        let mut old = merge_file(
            None,
            290,
            &HashMap::from([(1, record(290, 1)), (13, retained.clone())]),
        )
        .unwrap();
        for dno in [6, 1024] {
            let at = 12 + dno * 4;
            old[at..at + 4].copy_from_slice(&0xa5a5_5a5au32.to_le_bytes());
        }
        let replacement = record(290, 2);
        let appended = record(290, 11);
        let next = merge_file(
            Some(&old),
            290,
            &HashMap::from([(1, replacement.clone()), (11, appended.clone())]),
        )
        .unwrap();
        for (dno, expected) in [(1, replacement), (11, appended), (13, retained)] {
            assert_eq!(decode_record(&next, 290, dno).unwrap(), Some(expected));
        }
        for dno in [6, 1024] {
            assert!(decode_record(&next, 290, dno).unwrap().is_none());
        }
        old[16..20].copy_from_slice(&0xa5a5_5a5au32.to_le_bytes());
        assert!(merge_file(Some(&old), 290, &HashMap::new()).is_err());
    }

    #[test]
    fn legacy_images_are_preserved_and_unknown_boundaries_are_rejected() {
        let mut old = merge_file(None, 247, &HashMap::from([(0, record(247, 7))])).unwrap();
        old[8..12].copy_from_slice(&2u32.to_le_bytes());
        let image = [
            4u32.to_le_bytes().as_slice(),
            &1u32.to_le_bytes(),
            &2u32.to_le_bytes(),
            &3u32.to_le_bytes(),
            &[8, 9, 1, 2, 3],
        ]
        .concat();
        old.extend_from_slice(&image);
        let merged = merge_file(Some(&old), 247, &HashMap::from([(0, record(247, 8))])).unwrap();
        assert!(merged.ends_with(&image));
        // A staged image replaces the record in place, like a value.
        let staged = Record {
            kind: 1,
            aux: 0,
            variable: 0,
            raw_length: 14,
            payload: [2u32, 4]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .chain([7, 6, 5, 4, 3, 2])
                .collect(),
        };
        let replaced = merge_file(Some(&old), 247, &HashMap::from([(4, staged.clone())])).unwrap();
        assert_eq!(
            decode_record(&replaced, 247, 4).unwrap().unwrap(),
            staged,
            "a 247 image record keeps its two lengths"
        );
        assert!(decode_record(&replaced, 247, 0).unwrap().is_some());
        for (raw_length, cut) in [(13, 1), (14, 1), (13, 0)] {
            let mut broken = staged.clone();
            broken.raw_length = raw_length;
            broken.payload.truncate(14 - cut);
            assert!(merge_file(None, 247, &HashMap::from([(4, broken)])).is_err());
        }
        let mut invalid = old;
        let kind_at = invalid.len() - image.len() + 4;
        invalid[kind_at..kind_at + 4].copy_from_slice(&2u32.to_le_bytes());
        assert!(merge_file(Some(&invalid), 247, &HashMap::new()).is_err());
        assert!(decode_record(&invalid, 247, 4).is_err());
    }

    #[test]
    fn indexed_record_boundaries_and_identity_are_checked_before_copying() {
        let original = merge_file(None, 555, &HashMap::from([(1, record(555, 7))])).unwrap();
        for (at, value) in [
            (16, 1),
            (16, INDEX_END as u32 - 1),
            (16, u32::MAX),
            (INDEX_END, 2),
            (INDEX_END + 8, u32::MAX),
            (INDEX_END + 12, MAX_FILE as u32 + 1),
        ] {
            let mut invalid = original.clone();
            invalid[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(decode_record(&invalid, 555, 1).is_err(), "{at}: {value}");
        }
        for end in [0, 15, INDEX_END - 1, original.len() - 1] {
            assert!(decode_record(&original[..end], 555, 1).is_err());
        }
        assert!(decode_record(&original, 555, 0).is_err());
        assert!(decode_record(&original, 555, 1025).is_err());
        assert!(decode_record(&original, 481, 1).is_err());
        assert!(merge_file(None, 555, &HashMap::from([(1025, record(555, 0))])).is_err());
    }

    #[test]
    fn all_snappy_copy_tags_repeat_overlapping_output() {
        let packed = [12, 0, b'a', 1, 1, 10, 1, 0, 15, 1, 0, 0, 0];
        assert_eq!(unpack(&packed, 12, Codec::Snappy).unwrap(), b"aaaaaaaaaaaa");
        for (length, suffix) in [(256usize, vec![0x21, 0]), (65536, vec![3, 0, 0, 1, 0])] {
            let raw: Vec<u8> = (0..length).map(|n| n as u8).collect();
            let mut packed = pack(&raw, Codec::Snappy).unwrap();
            let old_prefix = if length < 16384 { 2 } else { 3 };
            packed.drain(..old_prefix);
            let copied = if length == 256 { 4 } else { 1 };
            let mut prefix = pack(&vec![0; length + copied], Codec::Snappy).unwrap();
            prefix.truncate(old_prefix);
            prefix.extend_from_slice(&packed);
            prefix.extend_from_slice(&suffix);
            let mut expected = raw;
            expected.extend_from_within(..copied);
            assert_eq!(
                unpack(&prefix, expected.len(), Codec::Snappy).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn codec_writers_cover_literal_and_stored_block_boundaries() {
        for codec in [Codec::Zlib, Codec::Snappy] {
            for length in [0, 1, 60, 61, 256, 257, 65535, 65536, 131071] {
                let input: Vec<u8> = (0..length).map(|n| (n * 17) as u8).collect();
                let packed = pack(&input, codec).unwrap();
                assert_eq!(unpack(&packed, input.len(), codec).unwrap(), input);
            }
        }
    }

    #[test]
    fn codec_writers_compress_repeats_and_keep_the_stored_bound() {
        let mut state = 1u32;
        let noise: Vec<u8> = (0..200_000)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 24) as u8
            })
            .collect();
        // Repeats at the largest distances of both formats, then a long run.
        let mut mixed = noise[..32_768].to_vec();
        mixed.extend_from_slice(&noise[..300]);
        mixed.extend_from_slice(&noise[..65_000]);
        mixed.extend_from_slice(&noise[..5_000]);
        mixed.extend_from_slice(&[7; 1_000]);
        for codec in [Codec::Zlib, Codec::Snappy] {
            let zeros = pack(&vec![0; 1 << 20], codec).unwrap();
            assert!(zeros.len() < 60_000, "{codec:?} {}", zeros.len());
            let packed = pack(&noise, codec).unwrap();
            assert!(packed.len() <= noise.len() + 32, "{codec:?}");
            for input in [&vec![0; 1 << 20], &noise, &mixed] {
                let packed = pack(input, codec).unwrap();
                assert!(unpack(&packed, input.len(), codec).unwrap() == *input);
            }
        }
    }

    #[test]
    fn malformed_codec_data_has_bounded_failure() {
        for packed in [
            vec![],
            vec![128],
            vec![255, 255, 255, 255, 16],
            vec![128, 128, 128, 128, 128, 0],
            vec![1, 0],
            vec![1, 1, 0],
            vec![1, 2, 1, 0],
            vec![1, 3, 1, 0, 0],
            vec![1, 252, 255, 255, 255, 255],
        ] {
            assert!(unpack(&packed, 1, Codec::Snappy).is_err());
        }
        let valid = pack(b"abcd", Codec::Snappy).unwrap();
        assert!(unpack(&valid, 3, Codec::Snappy).is_err());
        assert!(unpack(&valid, MAX_FILE + 1, Codec::Snappy).is_err());
        let mut trailing = valid;
        trailing.extend_from_slice(&[0, 0]);
        assert!(unpack(&trailing, 4, Codec::Snappy).is_err());
        let valid = pack(b"abcdef", Codec::Zlib).unwrap();
        for end in [0, 1, valid.len() - 1] {
            assert!(unpack(&valid[..end], 6, Codec::Zlib).is_err());
        }
        let mut invalid = valid.clone();
        *invalid.last_mut().unwrap() ^= 1;
        assert!(unpack(&invalid, 6, Codec::Zlib).is_err());
        invalid = valid;
        invalid.push(0);
        assert!(unpack(&invalid, 6, Codec::Zlib).is_err());
    }
}
