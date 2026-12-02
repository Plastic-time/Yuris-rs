use std::collections::HashMap;

use super::native::{Operands, boundaries, copy};
use super::value::{Bytes, MAX_TEXT, Place, Selection, Value};
use super::{Fault, Host, Program, State};

const MAX_BUFFERS: usize = 8;
const MAX_ROWS: usize = 70_000;

#[derive(Default)]
pub(super) struct TextFiles {
    rows: HashMap<u16, Vec<Bytes<'static>>>,
}

impl TextFiles {
    pub(super) fn row(&self, slot: u16, index: i64) -> Option<Value<'static>> {
        let rows = self.rows.get(&slot)?;
        let row = usize::try_from(index)
            .ok()
            .and_then(|index| rows.get(index));
        Some(row.cloned().map_or(Value::EMPTY, Value::String))
    }
}

pub(super) fn load<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<(), Fault> {
    let path = input.value(program, state, b"FILE")?.string()?;
    let place = input.place(program, state, b"LET")?;
    if place.prefix != b'$' || place.selection != Selection::Array {
        return Err(Fault::Invalid("TEXT FILE destination"));
    }
    let data = host.read_asset(path.get(), MAX_TEXT).map_err(Fault::Host)?;
    if data.len() > MAX_TEXT {
        return Err(Fault::Invalid("text file exceeds the byte limit"));
    }
    let rows = file_rows(&data)?;
    if !state.text_files.rows.contains_key(&place.slot)
        && state.text_files.rows.len() == MAX_BUFFERS
    {
        return Err(Fault::Invalid("text file buffer limit"));
    }
    let var = program.variable_mut(state, input.id, place.slot)?;
    if !matches!(var.sizes(), [n] if rows.len() < *n as usize) {
        return Err(Fault::Invalid("TEXT FILE destination capacity"));
    }
    var.reset(&place)?;
    for (index, row) in rows.iter().enumerate() {
        var.write(&cell(place.slot, b'$', index), Value::String(row.clone()))?;
    }
    state
        .text_files
        .rows
        .try_reserve(1)
        .map_err(Fault::Allocation)?;
    state.text_files.rows.insert(place.slot, rows);
    Ok(())
}

fn file_rows(mut data: &[u8]) -> Result<Vec<Bytes<'static>>, Fault> {
    let mut rows = Vec::new();
    if data.is_empty() {
        return Ok(rows);
    }
    loop {
        if rows.len() == MAX_ROWS {
            return Err(Fault::Invalid("text file exceeds the row limit"));
        }
        let end = data.iter().position(|&byte| matches!(byte, b'\r' | b'\n'));
        let line = &data[..end.unwrap_or(data.len())];
        let mut row = Vec::new();
        row.try_reserve_exact(line.len() + 1)
            .map_err(Fault::Allocation)?;
        row.extend_from_slice(line);
        // Blank source lines have CR too. An empty array element signals EOF.
        row.push(b'\r');
        rows.try_reserve(1).map_err(Fault::Allocation)?;
        rows.push(Bytes::owned(row)?);
        let Some(end) = end else { break };
        data = if data[end..].starts_with(b"\r\n") {
            &data[end + 2..]
        } else {
            &data[end + 1..]
        };
    }
    Ok(rows)
}

pub(super) fn product<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<bool, Fault> {
    match input.int(program, state, b"COM", -1)? {
        command @ (21 | 24) => {
            let folder = input.value(program, state, b"PSTR")?.string()?;
            let files = host.asset_list(folder.get()).map_err(Fault::Host)?;
            let count = files.len();
            let directory = program.variable_mut(state, input.id, 14)?;
            if !matches!(directory.sizes(), [n] if count <= *n as usize) {
                return Err(Fault::Invalid("asset directory capacity"));
            }
            directory.reset(&Place {
                slot: 14,
                prefix: b'$',
                selection: Selection::Array,
            })?;
            for (index, name) in files.into_iter().enumerate() {
                let name = Bytes::owned(name)?;
                let value = if command == 24 {
                    folder.join(&name)?
                } else {
                    name
                };
                directory.write(&cell(14, b'$', index), Value::String(value))?;
            }
            program.variable_mut(state, input.id, 15)?.write(
                &Place {
                    slot: 15,
                    prefix: b'@',
                    selection: Selection::Scalar,
                },
                Value::Integer(count as i64),
            )?;
        }
        22 => {
            let text = input.value(program, state, b"PSTR")?.string()?;
            let strings = slot(input.int(program, state, b"PINT", -1)?)?;
            let kinds = slot(input.int(program, state, b"PINT2", -1)?)?;
            let tokens = label_tokens(text.get());
            for (index, &(kind, bytes)) in tokens.iter().enumerate() {
                program
                    .variable_mut(state, input.id, strings)?
                    .write(&cell(strings, b'$', index), Value::String(copy(bytes)?))?;
                program
                    .variable_mut(state, input.id, kinds)?
                    .write(&cell(kinds, b'@', index), Value::Integer(kind))?;
            }
            input.let_value(program, state, Value::Integer(tokens.len() as i64))?;
        }
        23 => {
            let handle = slot(input.int(program, state, b"PINT", -1)?)?;
            let lengths = slot(input.int(program, state, b"PINT2", -1)?)?;
            let rows = state
                .text_files
                .rows
                .get(&handle)
                .ok_or(Fault::Invalid("TEXT FILE handle"))?;
            let mut sizes = Vec::new();
            sizes
                .try_reserve_exact(rows.len())
                .map_err(Fault::Allocation)?;
            sizes.extend(rows.iter().map(|row| row.get().len()));
            let var = program.variable_mut(state, input.id, lengths)?;
            for (index, &size) in sizes.iter().enumerate() {
                var.write(&cell(lengths, b'@', index), Value::Integer(size as i64))?;
            }
            var.write(&cell(lengths, b'@', sizes.len()), Value::Integer(0))?;
            input.let_value(program, state, Value::Integer(sizes.len() as i64))?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn slot(handle: i64) -> Result<u16, Fault> {
    let (slot, offset, _) = address_parts(handle);
    if offset != 0 {
        return Err(Fault::Invalid("expected the start of a variable"));
    }
    Ok(slot)
}

pub(super) fn address(slot: u16, offset: u32, declaration: Option<usize>) -> i64 {
    let declaration = declaration.map_or(0, |index| index as u64 + 1);
    ((declaration << 48) | (u64::from(offset) << 16) | u64::from(slot)) as i64
}

pub(super) fn address_parts(value: i64) -> (u16, i64, Option<usize>) {
    let value = value as u64;
    (
        value as u16,
        i64::from((value >> 16) as u32),
        ((value >> 48) as usize).checked_sub(1),
    )
}

fn cell(slot: u16, prefix: u8, index: usize) -> Place {
    Place {
        slot,
        prefix,
        selection: Selection::Cell(vec![index as i64]),
    }
}

fn label_tokens(line: &[u8]) -> Vec<(i64, &[u8])> {
    let first = line
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(line.len());
    let prefix = &line[..first];
    let line = &line[first..];
    let (kind, line) = match line {
        [b'#', b'=', rest @ ..] => (57, rest),
        [b'#', rest @ ..] => (57, rest),
        [b'\\', rest @ ..] => (51, rest),
        _ => return Vec::new(),
    };
    let end = boundaries(line)
        .find(|&at| line[at].is_ascii_whitespace() || line[at] == b'(')
        .unwrap_or(line.len());
    let mut tokens = Vec::with_capacity(3);
    if !prefix.is_empty() {
        tokens.push((32, prefix));
    }
    tokens.push((kind, &[]));
    tokens.push((0, &line[..end]));
    tokens
}

#[cfg(test)]
mod tests {
    use super::{address, address_parts, file_rows, label_tokens};

    #[test]
    fn text_file_keeps_cr_tokens_for_blank_lines_and_the_final_row() {
        let rows = file_rows(b"\r\nxyz\r\n\na\rb\n").unwrap();
        assert_eq!(
            rows.iter().map(super::Bytes::get).collect::<Vec<_>>(),
            [b"\r".as_slice(), b"xyz\r", b"\r", b"a\r", b"b\r", b"\r"]
        );
    }

    #[test]
    fn label_scanner_retains_script_token_types() {
        assert_eq!(
            label_tokens(b"#START"),
            [(57, b"".as_slice()), (0, b"START")]
        );
        assert_eq!(
            label_tokens(b" \\SEL(a,b)"),
            [(32, b" ".as_slice()), (51, b""), (0, b"SEL")]
        );
        assert!(label_tokens(b"// #HIDDEN").is_empty());
    }

    #[test]
    fn label_scanner_consumes_the_whole_hash_assignment_marker() {
        assert_eq!(
            label_tokens(b"#=START"),
            [(57, b"".as_slice()), (0, b"START")]
        );
        assert_eq!(
            label_tokens(b" #=NEXT(x)"),
            [(32, b" ".as_slice()), (57, b""), (0, b"NEXT")]
        );
        assert_eq!(
            label_tokens(b"\\=MACRO"),
            [(51, b"".as_slice()), (0, b"=MACRO")]
        );
    }

    #[test]
    fn handles_retain_declaration_identity_and_large_indices() {
        assert_eq!(
            address_parts(address(52, 70_000, Some(64_000))),
            (52, 70_000, Some(64_000))
        );
        assert_eq!(address_parts(address(255, 0, None)), (255, 0, None));
    }
}
