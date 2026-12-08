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
            let folder = if command == 24 {
                let mut path = Vec::new();
                path.try_reserve_exact(folder.get().len())
                    .map_err(Fault::Allocation)?;
                path.extend_from_slice(folder.get());
                for at in boundaries(folder.get()) {
                    if path[at] == b'/' {
                        path[at] = b'\\';
                    }
                }
                Bytes::owned(path)?
            } else {
                folder
            };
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
            // PINT3 holds the block-comment state between lines. A call without it
            // is unobserved; it starts outside a comment and stores nothing.
            let comment = match input.argument(b"PINT3") {
                Some(_) => Some(slot(input.int(program, state, b"PINT3", -1)?)?),
                None => None,
            };
            let open = match comment {
                Some(at) => match program.variable_mut(state, input.id, at)?.flat_value(0) {
                    Value::Integer(value) => *value,
                    // Native reads the stored qword of a variable at 1000 or above.
                    Value::Float(value) => value.to_bits() as i64,
                    Value::String(_) => return Err(Fault::Invalid("PRODUCT comment state type")),
                },
                None => 0,
            };
            let text = text.get();
            let text = &text[..text.iter().position(|&b| b == 0).unwrap_or(text.len())];
            let scan = scenario_tokens(text, open)?;
            for write in &scan.writes {
                match *write {
                    TokenWrite::Kind(index, kind) => {
                        integer_cell(program.variable_mut(state, input.id, kinds)?, index, kind)?;
                    }
                    TokenWrite::Text(index, bytes) => {
                        let var = program.variable_mut(state, input.id, strings)?;
                        if index < var.flat_len() {
                            if !matches!(var.flat_value(0), Value::String(_)) {
                                return Err(Fault::Invalid("PRODUCT token text destination"));
                            }
                            var.write_flat(index, Value::String(copy(bytes)?))?;
                        }
                    }
                }
            }
            if let (Some(at), Some(value)) = (comment, scan.comment) {
                integer_cell(program.variable_mut(state, input.id, at)?, 0, value)?;
            }
            input.let_value(program, state, Value::Integer(scan.count as i64))?;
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
        29 if input.script.header.version == 555 && input.argument(b"LET").is_some() => {
            let mode = host.resource_mode().map_err(Fault::Host)?;
            input.let_value(program, state, Value::Integer(i64::from(mode)))?;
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

/// Native writes a kind as an integer or float cell and skips indices outside the array.
fn integer_cell(
    var: &mut super::storage::Variable<'_>,
    index: usize,
    value: i64,
) -> Result<(), Fault> {
    if index >= var.flat_len() {
        return Ok(());
    }
    let value = match var.flat_value(0) {
        Value::Integer(_) => Value::Integer(value),
        Value::Float(_) => Value::Float(value as f64),
        Value::String(_) => return Err(Fault::Invalid("PRODUCT integer destination")),
    };
    var.write_flat(index, value)
}

/// One cell write of the scenario tokenizer, in native order.
#[derive(Debug, PartialEq)]
enum TokenWrite<'t> {
    Kind(usize, i64),
    Text(usize, &'t [u8]),
}

struct Scan<'t> {
    writes: Vec<TokenWrite<'t>>,
    count: usize,
    /// The comment state to store, or None when `//` returned early.
    comment: Option<i64>,
}

#[derive(Clone, Copy)]
enum Mode {
    Ready,
    Word,
    Quoted,
    Spaces,
    Tabs,
    Comment,
}

fn lead(byte: u8) -> bool {
    matches!(byte, 0x81..=0x9f | 0xe0..=0xfc)
}

/// Drapri 555 `0x45a874`, the tokenizer behind PRODUCT COM=22.
///
/// Words of ASCII letters, digits, `_`, `.`, `/` and double-byte characters
/// have kind 32; a word may start with `-`. Quoted text is 31 and keeps its
/// quotes. Spaces, tabs and `;` produce nothing. `\ ( ) , @ $ #` are 51–57 and
/// `#=` is one `#`. `++` is 11 and `+=` is 12; the native `-=`, `*=` and `/=`
/// branches test `+` again, so those characters fall through to kind 16 like
/// every other single byte, CR included. `//` ends the scan with a kind-0 CR
/// and leaves the stored comment state unchanged. `/*` opens a comment that
/// may span calls; inside it a CR is a kind-0 token, and `*/` writes its text
/// at the next index without counting it. A word or quote still open at the
/// end of the input is dropped.
fn scenario_tokens(text: &[u8], open: i64) -> Result<Scan<'_>, Fault> {
    fn push<'t>(writes: &mut Vec<TokenWrite<'t>>, write: TokenWrite<'t>) -> Result<(), Fault> {
        writes.try_reserve(1).map_err(Fault::Allocation)?;
        writes.push(write);
        Ok(())
    }
    let mut writes = Vec::new();
    let mut comment = open;
    let mut mode = if open != 0 {
        Mode::Comment
    } else {
        Mode::Ready
    };
    let (mut at, mut start, mut count) = (0usize, 0usize, 0usize);
    while at < text.len() {
        let byte = text[at];
        let next = text.get(at + 1).copied().unwrap_or(0);
        let width = if lead(byte) { 2 } else { 1 };
        match mode {
            Mode::Ready => {}
            Mode::Quoted => {
                if matches!(byte, b'"' | b'\r') {
                    push(&mut writes, TokenWrite::Kind(count, 31))?;
                    push(&mut writes, TokenWrite::Text(count, &text[start..=at]))?;
                    count += 1;
                    at += width;
                    start = at;
                    mode = Mode::Ready;
                } else {
                    at += 1;
                }
                continue;
            }
            Mode::Spaces | Mode::Tabs => {
                let blank = if matches!(mode, Mode::Spaces) {
                    b' '
                } else {
                    b'\t'
                };
                if byte == blank {
                    at += 1;
                    continue;
                }
                start = at;
                mode = Mode::Ready;
            }
            Mode::Word => {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'/') || lead(byte)
                {
                    at += width;
                    continue;
                }
                push(&mut writes, TokenWrite::Kind(count, 32))?;
                push(&mut writes, TokenWrite::Text(count, &text[start..at]))?;
                count += 1;
                start = at;
                mode = Mode::Ready;
            }
            Mode::Comment => {
                if byte == b'*' && next == b'/' {
                    push(&mut writes, TokenWrite::Text(count, &text[start..at + 2]))?;
                    at += 2;
                    start = at;
                    mode = Mode::Ready;
                    comment = 0;
                } else if byte == b'\r' {
                    push(&mut writes, TokenWrite::Kind(count, 0))?;
                    push(&mut writes, TokenWrite::Text(count, b"\r"))?;
                    count += 1;
                    at += 1;
                } else {
                    at += 1;
                }
                continue;
            }
        }
        let single = |kind| (kind, &text[at..at + 1], 1);
        let token = match byte {
            b'0'..=b'9' | b'-' | b'A'..=b'Z' | b'a'..=b'z' | b'_' | b'.' => {
                at += 1;
                mode = Mode::Word;
                continue;
            }
            _ if lead(byte) => {
                at += width;
                mode = Mode::Word;
                continue;
            }
            b'"' => {
                at += 1;
                mode = Mode::Quoted;
                continue;
            }
            b' ' | b'\t' => {
                at += 1;
                mode = if byte == b' ' {
                    Mode::Spaces
                } else {
                    Mode::Tabs
                };
                continue;
            }
            b'/' if next == b'/' => {
                push(&mut writes, TokenWrite::Kind(count, 0))?;
                push(&mut writes, TokenWrite::Text(count, b"\r"))?;
                return Ok(Scan {
                    writes,
                    count: count + 1,
                    comment: None,
                });
            }
            b'/' if next == b'*' => {
                at += 1;
                comment = 1;
                mode = Mode::Comment;
                continue;
            }
            b'\\' => single(51),
            b'(' => single(52),
            b')' => single(53),
            b',' => single(54),
            b'@' => single(55),
            b'$' => single(56),
            b'#' if next == b'=' => (57, &b"#"[..], 2),
            b'#' => single(57),
            b'+' if next == b'+' => (11, &text[at..at + 2], 2),
            b'+' if next == b'=' => (12, &text[at..at + 2], 2),
            b';' => {
                at += 1;
                start = at;
                continue;
            }
            // Native copies from the token start through this byte.
            _ => (16, &text[start..=at], 1),
        };
        let (kind, bytes, length) = token;
        push(&mut writes, TokenWrite::Kind(count, kind))?;
        push(&mut writes, TokenWrite::Text(count, bytes))?;
        count += 1;
        at += length;
        start = at;
    }
    Ok(Scan {
        writes,
        count,
        comment: Some(comment),
    })
}

#[cfg(test)]
mod tests {
    use super::{TokenWrite, address, address_parts, file_rows, scenario_tokens};

    #[test]
    fn archive_directory_paths_match_native_saved_names() {
        use crate::vm::{Host, Program, Site, native::Operands, value::Value};
        use crate::ybn::{
            Command, CommandArgument, Commands, Labels, Script, Variable, VariableInitial,
            VariableScope, Variables,
        };
        use std::{collections::HashMap, io};

        struct Directory<'a>(&'a [u8], bool);
        impl Host for Directory<'_> {
            fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
                Ok(())
            }
            fn asset_list(&mut self, folder: &[u8]) -> io::Result<Vec<Vec<u8>>> {
                assert_eq!(folder, self.0);
                Ok(vec![b"first.txt".to_vec(), b"second.txt".to_vec()])
            }
            fn resource_mode(&mut self) -> io::Result<bool> {
                Ok(self.1)
            }
        }

        let commands = Commands {
            reserved: 0,
            commands: vec![Command {
                name: b"PRODUCT",
                arguments: [b"COM".as_slice(), b"PSTR", b"LET"]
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
        let variables = Variables {
            variables: [
                (14, vec![4], VariableInitial::StringExpression(&[])),
                (15, vec![], VariableInitial::Integer(0)),
                (1000, vec![], VariableInitial::StringExpression(&[])),
                (1001, vec![2], VariableInitial::StringExpression(&[])),
            ]
            .into_iter()
            .map(|(slot, dimensions, initial)| Variable {
                scope: VariableScope::Global,
                extension: 0,
                script_id: 1,
                slot,
                dimensions,
                initial,
            })
            .collect(),
        };
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![],
        };
        for (folder, native) in [
            (b"catalog/sub/".as_slice(), b"catalog\\sub\\".as_slice()),
            (b"catalog/\x83\\/", b"catalog\\\x83\\\\"),
            (b"catalog\\sub\\", b"catalog\\sub\\"),
        ] {
            for (command, mode) in [(21i64, false), (24, true), (29, false), (29, true)] {
                let fields = [
                    (
                        0u16,
                        1u8,
                        [b"L\x08\0".as_slice(), &command.to_le_bytes()].concat(),
                    ),
                    if command == 29 {
                        (2, 1, b"H\x03\0@\x0f\0".to_vec())
                    } else {
                        (1, 3, b"H\x03\0$\xe8\x03".to_vec())
                    },
                ];
                let mut arguments = Vec::new();
                let mut resources = Vec::new();
                for (id, kind, field) in fields {
                    arguments.extend(id.to_le_bytes());
                    arguments.extend([kind, 0]);
                    arguments.extend((field.len() as u32).to_le_bytes());
                    arguments.extend((resources.len() as u32).to_le_bytes());
                    resources.extend(field);
                }
                let mut bytes = b"YSTB".to_vec();
                bytes.extend(555u32.to_le_bytes());
                for word in [1, 4, arguments.len() as u32, resources.len() as u32, 4, 0] {
                    bytes.extend(word.to_le_bytes());
                }
                bytes.extend([0, 2, 0, 0]);
                bytes.extend(arguments);
                bytes.extend(resources);
                bytes.extend(1u32.to_le_bytes());
                let scripts =
                    HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
                let program = Program {
                    scripts: &scripts,
                    commands: &commands,
                    labels: &labels,
                    variables: &variables,
                    script_index: None,
                };
                let mut state = crate::vm::ymv::tests::state(&program, 555);
                program
                    .store(
                        &mut state,
                        1,
                        &super::Place {
                            slot: 1000,
                            prefix: b'$',
                            selection: super::Selection::Scalar,
                        },
                        Value::String(super::Bytes::Borrowed(folder)),
                    )
                    .unwrap();
                let script = &scripts[&1];
                let instruction = script.instructions().first().unwrap();
                let input = Operands {
                    script,
                    id: 1,
                    command: &commands.commands[0],
                    args: script.arguments(instruction),
                };
                assert!(
                    super::product(&program, &mut state, &input, &mut Directory(folder, mode))
                        .unwrap()
                );
                if command == 29 {
                    assert_eq!(
                        program
                            .read(
                                &state,
                                1,
                                &super::Place {
                                    slot: 15,
                                    prefix: b'@',
                                    selection: super::Selection::Scalar,
                                }
                            )
                            .unwrap(),
                        Value::Integer(i64::from(mode))
                    );
                    continue;
                }
                for (index, leaf) in [b"first.txt".as_slice(), b"second.txt"]
                    .into_iter()
                    .enumerate()
                {
                    let expected = if command == 24 {
                        [native, leaf].concat()
                    } else {
                        leaf.to_vec()
                    };
                    let name = program
                        .read(&state, 1, &super::cell(14, b'$', index))
                        .unwrap();
                    assert_eq!(name.clone().string().unwrap().get(), expected);
                    program
                        .store(
                            &mut state,
                            1,
                            &super::cell(1001, b'$', index),
                            Value::String(super::Bytes::owned(expected).unwrap()),
                        )
                        .unwrap();
                    assert_eq!(
                        program
                            .variable_mut(&mut state, 1, 1001)
                            .unwrap()
                            .find(&name, 0)
                            .unwrap(),
                        index as i64
                    );
                }
            }
        }
    }

    #[test]
    fn text_file_keeps_cr_tokens_for_blank_lines_and_the_final_row() {
        let rows = file_rows(b"\r\nxyz\r\n\na\rb\n").unwrap();
        assert_eq!(
            rows.iter().map(super::Bytes::get).collect::<Vec<_>>(),
            [b"\r".as_slice(), b"xyz\r", b"\r", b"a\r", b"b\r", b"\r"]
        );
    }

    #[test]
    fn product_tokenizer_keeps_comment_state_and_skips_cells_past_the_arrays() {
        use crate::vm::{Host, Program, Site, native::Operands, value::Value};
        use crate::ybn::{
            Command, CommandArgument, Commands, Labels, Script, Variable, VariableInitial,
            VariableScope, Variables,
        };
        use std::{collections::HashMap, io};

        struct Quiet;
        impl Host for Quiet {
            fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
                Ok(())
            }
        }
        let names = [
            b"COM".as_slice(),
            b"PSTR",
            b"PINT",
            b"PINT2",
            b"PINT3",
            b"LET",
        ];
        let commands = Commands {
            reserved: 0,
            commands: vec![Command {
                name: b"PRODUCT",
                arguments: names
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
        let variables = Variables {
            variables: [
                (15, vec![], VariableInitial::Integer(0)),
                (1000, vec![], VariableInitial::StringExpression(&[])),
                (2000, vec![4], VariableInitial::StringExpression(&[])),
                (2001, vec![4], VariableInitial::Integer(-1)),
                (2002, vec![], VariableInitial::Integer(0)),
            ]
            .into_iter()
            .map(|(slot, dimensions, initial)| Variable {
                scope: VariableScope::Global,
                extension: 0,
                script_id: 1,
                slot,
                dimensions,
                initial,
            })
            .collect(),
        };
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![],
        };
        let literal = |value: i64| [b"L\x08\0".as_slice(), &value.to_le_bytes()].concat();
        let fields = [
            (1u8, literal(22)),
            (3, b"H\x03\0$\xe8\x03".to_vec()),
            (1, literal(address(2000, 0, None))),
            (1, literal(address(2001, 0, None))),
            (1, literal(address(2002, 0, None))),
            (1, b"H\x03\0@\x0f\0".to_vec()),
        ];
        let mut arguments = Vec::new();
        let mut resources = Vec::new();
        for (id, (kind, field)) in fields.into_iter().enumerate() {
            arguments.extend((id as u16).to_le_bytes());
            arguments.extend([kind, 0]);
            arguments.extend((field.len() as u32).to_le_bytes());
            arguments.extend((resources.len() as u32).to_le_bytes());
            resources.extend(field);
        }
        let mut bytes = b"YSTB".to_vec();
        bytes.extend(555u32.to_le_bytes());
        for word in [1, 4, arguments.len() as u32, resources.len() as u32, 4, 0] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend([0, 6, 0, 0]);
        bytes.extend(arguments);
        bytes.extend(resources);
        bytes.extend(1u32.to_le_bytes());
        let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        };
        let mut state = crate::vm::ymv::tests::state(&program, 555);
        let script = &scripts[&1];
        let scalar = |slot, prefix| super::Place {
            slot,
            prefix,
            selection: super::Selection::Scalar,
        };
        // The stored state continues the comment; the fifth token of the second
        // line has no cell. The first line leaves -1 kinds after its two tokens.
        for (text, count, open, expected) in [
            (
                b"a /* x\r".as_slice(),
                2,
                1,
                row(&[(32, b"a"), (0, b"\r"), (-1, b""), (-1, b"")]),
            ),
            (
                b"y */b c d e\r",
                5,
                0,
                row(&[(32, b"b"), (32, b"c"), (32, b"d"), (32, b"e")]),
            ),
        ] {
            program
                .store(
                    &mut state,
                    1,
                    &scalar(1000, b'$'),
                    Value::String(super::Bytes::Borrowed(text)),
                )
                .unwrap();
            let instruction = script.instructions().first().unwrap();
            let input = Operands {
                script,
                id: 1,
                command: &commands.commands[0],
                args: script.arguments(instruction),
            };
            assert!(super::product(&program, &mut state, &input, &mut Quiet).unwrap());
            let cells = (0..4)
                .map(|index| {
                    let kind = program
                        .read(&state, 1, &super::cell(2001, b'@', index))
                        .unwrap();
                    let text = program
                        .read(&state, 1, &super::cell(2000, b'$', index))
                        .unwrap();
                    let (Value::Integer(kind), Value::String(text)) = (kind, text) else {
                        panic!("token cell types")
                    };
                    (kind, text.get().to_vec())
                })
                .collect::<Vec<_>>();
            assert_eq!(cells, expected);
            assert_eq!(
                program.read(&state, 1, &scalar(15, b'@')).unwrap(),
                Value::Integer(count)
            );
            assert_eq!(
                program.read(&state, 1, &scalar(2002, b'@')).unwrap(),
                Value::Integer(open)
            );
        }
    }

    /// Counted tokens as (kind, text); a later write at the same index wins, as in native.
    fn tokens(text: &[u8], open: i64) -> (Vec<(i64, Vec<u8>)>, Option<i64>) {
        let scan = scenario_tokens(text, open).unwrap();
        let mut cells = vec![(-1, Vec::new()); scan.count + 1];
        for write in scan.writes {
            match write {
                TokenWrite::Kind(index, kind) => cells[index].0 = kind,
                TokenWrite::Text(index, bytes) => cells[index].1 = bytes.to_vec(),
            }
        }
        cells.truncate(scan.count);
        (cells, scan.comment)
    }

    fn row(items: &[(i64, &[u8])]) -> Vec<(i64, Vec<u8>)> {
        items
            .iter()
            .map(|&(kind, text)| (kind, text.to_vec()))
            .collect()
    }

    #[test]
    fn scenario_tokens_follow_the_native_word_and_symbol_kinds() {
        let (cells, comment) = tokens(b"\\BG.CMXYZ(    0, 1470, -90)\r", 0);
        assert_eq!(
            cells,
            row(&[
                (51, b"\\"),
                (32, b"BG.CMXYZ"),
                (52, b"("),
                (32, b"0"),
                (54, b","),
                (32, b"1470"),
                (54, b","),
                (32, b"-90"),
                (53, b")"),
                (16, b"\r"),
            ])
        );
        assert_eq!(comment, Some(0));
        // Shift-JIS text joins one word after (ID:0003).
        let (cells, _) = tokens(b"(ID:0003)\x82\xa0\x82\xa2\r", 0);
        assert_eq!(
            cells,
            row(&[
                (52, b"("),
                (32, b"ID"),
                (16, b":"),
                (32, b"0003"),
                (53, b")"),
                (32, b"\x82\xa0\x82\xa2"),
                (16, b"\r"),
            ])
        );
        let (cells, _) = tokens(b"#=START\r#NEXT @a $b;\t\"q w\"", 0);
        assert_eq!(
            cells,
            row(&[
                (57, b"#"),
                (32, b"START"),
                (16, b"\r"),
                (57, b"#"),
                (32, b"NEXT"),
                (55, b"@"),
                (32, b"a"),
                (56, b"$"),
                (32, b"b"),
                (31, b"\"q w\""),
            ])
        );
        // An unterminated quote keeps its CR; a word still open at the end is dropped.
        assert_eq!(tokens(b"\"ab\rcd", 0).0, row(&[(31, b"\"ab\r")]));
    }

    #[test]
    fn scenario_tokens_keep_the_native_plus_branches() {
        // Native -=, *= and /= branches test '+' again, so they never match.
        let (cells, _) = tokens(b"a++ b+= c-= d*= e/=\r", 0);
        assert_eq!(
            cells,
            row(&[
                (32, b"a"),
                (11, b"++"),
                (32, b"b"),
                (12, b"+="),
                (32, b"c"),
                (32, b"-"),
                (16, b"="),
                (32, b"d"),
                (16, b"*"),
                (16, b"="),
                (32, b"e/"),
                (16, b"="),
                (16, b"\r"),
            ])
        );
    }

    #[test]
    fn scenario_comments_span_calls_and_line_comments_return_early() {
        assert_eq!(tokens(b"// #HIDDEN\r", 0), (row(&[(0, b"\r")]), None));
        assert_eq!(
            tokens(b"a /* x\r", 0),
            (row(&[(32, b"a"), (0, b"\r")]), Some(1))
        );
        // A word continues through '/', so a comment marker right after it is text.
        assert_eq!(
            tokens(b"a/* x\r", 0),
            (
                row(&[(32, b"a/"), (16, b"*"), (32, b"x"), (16, b"\r")]),
                Some(0)
            )
        );
        // A continued comment ends at */, whose uncounted text b then overwrites.
        assert_eq!(
            tokens(b"y */b\r", 1),
            (row(&[(32, b"b"), (16, b"\r")]), Some(0))
        );
        let scan = scenario_tokens(b"y */", 1).unwrap();
        assert_eq!(
            (scan.count, scan.writes),
            (0, vec![TokenWrite::Text(0, b"y */")])
        );
        // A // after */ returns before the cleared state is stored.
        assert_eq!(tokens(b"x*/ //\r", 1), (row(&[(0, b"\r")]), None));
        // /* consumes one byte, so /*/ closes at once.
        assert_eq!(
            tokens(b"/*/a\r", 0),
            (row(&[(32, b"a"), (16, b"\r")]), Some(0))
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
