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
            // PINT3 holds the block-comment state between lines. Drapri's only
            // call passes an integer variable. Native reads integer storage, which
            // a float variable lacks, and reads variable 0 when PINT3 is omitted.
            // Host policy: a float state is read like any integer operand, and a
            // call without PINT3 starts outside a comment and stores nothing.
            let comment = match input.argument(b"PINT3") {
                Some(_) => Some(slot(input.int(program, state, b"PINT3", -1)?)?),
                None => None,
            };
            let open = match comment {
                Some(at) => program
                    .variable_mut(state, input.id, at)?
                    .flat_value(0)
                    .int()
                    .map_err(|_| Fault::Invalid("PRODUCT comment state type"))?,
                None => 0,
            };
            let text = text.get();
            let text = &text[..text.iter().position(|&b| b == 0).unwrap_or(text.len())];
            let scan = scenario_tokens(text, open, |write| {
                let (at, index, value) = match write {
                    TokenWrite::Kind(index, kind) => (kinds, index, Value::Integer(kind)),
                    TokenWrite::Text(index, bytes) => {
                        (strings, index, Value::String(Bytes::Borrowed(bytes)))
                    }
                };
                token_cell(program.variable_mut(state, input.id, at)?, index, value)
            })?;
            if let (Some(at), Some(value)) = (comment, scan.comment) {
                let var = program.variable_mut(state, input.id, at)?;
                token_cell(var, 0, Value::Integer(value))?;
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
        selection: Selection::Cell([index as i64].into()),
    }
}

/// Native skips a tokenizer write past the end of its array. Otherwise text
/// needs a string array, and a kind or comment state, passed as an integer,
/// is stored as an integer or float cell.
fn token_cell(
    var: &mut super::storage::Variable<'_>,
    index: usize,
    value: Value<'_>,
) -> Result<(), Fault> {
    if index >= var.flat_len() {
        return Ok(());
    }
    let value = match (var.flat_value(0), value) {
        (Value::String(_), Value::String(text)) => Value::String(copy(text.get())?),
        (Value::Integer(_), Value::Integer(number)) => Value::Integer(number),
        (Value::Float(_), Value::Integer(number)) => Value::Float(number as f64),
        (_, Value::String(_)) => return Err(Fault::Invalid("PRODUCT token text destination")),
        _ => return Err(Fault::Invalid("PRODUCT integer destination")),
    };
    var.write_flat(index, value)
}

/// One cell write of the scenario tokenizer, in native order.
#[derive(Debug, PartialEq)]
enum TokenWrite<'t> {
    Kind(usize, i64),
    Text(usize, &'t [u8]),
}

struct Scan {
    count: usize,
    /// The comment state to store, or None when `//` returned early.
    comment: Option<i64>,
}

#[derive(Clone, Copy)]
enum Mode {
    Ready,
    Word,
    Quoted,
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
/// `#=` is one `#`. `++` is 11 and `+=` is 12. The native `-=`, `*=` and `/=`
/// branches test `+` again and are never taken: `-` starts a word, a `/` after
/// a word continues it, and the rest are single bytes of kind 16 like every
/// other byte, CR included. Writes go to `write` as they happen, in native
/// order, so out-of-range cells cost nothing. `//` ends the scan with a kind-0 CR
/// and leaves the stored comment state unchanged. `/*` opens a comment that
/// may span calls; inside it a CR is a kind-0 token, and `*/` writes its text
/// at the next index without counting it. A word or quote still open at the
/// end of the input is dropped.
fn scenario_tokens<'t>(
    text: &'t [u8],
    open: i64,
    mut write: impl FnMut(TokenWrite<'t>) -> Result<(), Fault>,
) -> Result<Scan, Fault> {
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
                    write(TokenWrite::Kind(count, 31))?;
                    write(TokenWrite::Text(count, &text[start..=at]))?;
                    count += 1;
                    at += width;
                    start = at;
                    mode = Mode::Ready;
                } else {
                    at += 1;
                }
                continue;
            }
            Mode::Word => {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'/') || lead(byte)
                {
                    at += width;
                    continue;
                }
                write(TokenWrite::Kind(count, 32))?;
                write(TokenWrite::Text(count, &text[start..at]))?;
                count += 1;
                start = at;
                mode = Mode::Ready;
            }
            Mode::Comment => {
                if byte == b'*' && next == b'/' {
                    write(TokenWrite::Text(count, &text[start..at + 2]))?;
                    at += 2;
                    start = at;
                    mode = Mode::Ready;
                    comment = 0;
                } else if byte == b'\r' {
                    write(TokenWrite::Kind(count, 0))?;
                    write(TokenWrite::Text(count, b"\r"))?;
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
            b'/' if next == b'/' => {
                write(TokenWrite::Kind(count, 0))?;
                write(TokenWrite::Text(count, b"\r"))?;
                return Ok(Scan {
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
            // Native keeps space and tab runs in their own states; neither
            // writes anything, so skipping each byte is equivalent.
            b' ' | b'\t' | b';' => {
                at += 1;
                start = at;
                continue;
            }
            _ => single(16),
        };
        let (kind, bytes, length) = token;
        write(TokenWrite::Kind(count, kind))?;
        write(TokenWrite::Text(count, bytes))?;
        count += 1;
        at += length;
        start = at;
    }
    Ok(Scan {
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

    #[derive(Clone, Debug, PartialEq)]
    enum Cell {
        I(i64),
        F(f64),
        S(Vec<u8>),
    }

    fn owned(value: &crate::vm::value::Value<'_>) -> Cell {
        use crate::vm::value::Value;
        match value {
            Value::Integer(value) => Cell::I(*value),
            Value::Float(value) => Cell::F(*value),
            Value::String(value) => Cell::S(value.get().to_vec()),
        }
    }

    /// The count in @15, cells 0..=4 of the text and kind arrays (4 is past
    /// their end) and the comment state after one PRODUCT COM=22 call.
    type Snapshot = (Cell, Vec<Cell>, Vec<Cell>, Cell);
    /// A failed call keeps its reason and the variables as it left them.
    type Outcome = Result<Snapshot, (&'static str, Snapshot)>;

    fn product_lines(
        types: [crate::ybn::VariableInitial<'static>; 3],
        lines: &[&'static [u8]],
    ) -> Vec<Outcome> {
        product_calls(types, lines, true)
    }

    /// Runs PRODUCT COM=22 on each line with token texts in 2000[4], kinds in
    /// 2001[4] and the comment state in 2002, declared with `types` in that
    /// order. Without `pint3` the call omits PINT3; 2002 is still read back.
    fn product_calls(
        types: [crate::ybn::VariableInitial<'static>; 3],
        lines: &[&'static [u8]],
        pint3: bool,
    ) -> Vec<Outcome> {
        use crate::vm::{Fault, Host, Program, Site, native::Operands, value::Value};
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
        let [strings, kinds, comment] = types;
        let variables = Variables {
            variables: [
                (15, vec![], VariableInitial::Integer(0)),
                (1000, vec![], VariableInitial::StringExpression(&[])),
                (2000, vec![4], strings),
                (2001, vec![4], kinds),
                (2002, vec![], comment),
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
        let fields = fields
            .into_iter()
            .enumerate()
            .filter(|&(id, _)| pint3 || names[id] != b"PINT3")
            .collect::<Vec<_>>();
        let mut arguments = Vec::new();
        let mut resources = Vec::new();
        let count = fields.len() as u8;
        for (id, (kind, field)) in fields {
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
        bytes.extend([0, count, 0, 0]);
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
        let line = super::Place {
            slot: 1000,
            prefix: b'$',
            selection: super::Selection::Scalar,
        };
        let mut outcomes = Vec::new();
        for &text in lines {
            program
                .store(
                    &mut state,
                    1,
                    &line,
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
            let result = super::product(&program, &mut state, &input, &mut Quiet);
            let mut read = |slot, cells: usize| {
                let var = program.variable_mut(&mut state, 1, slot).unwrap();
                (0..cells)
                    .map(|index| owned(var.flat_value(index)))
                    .collect::<Vec<_>>()
            };
            let texts = read(2000, 5);
            let kinds = read(2001, 5);
            let count = read(15, 1).remove(0);
            let comment = read(2002, 1).remove(0);
            let snapshot = (count, texts, kinds, comment);
            outcomes.push(match result {
                Ok(handled) => {
                    assert!(handled);
                    Ok(snapshot)
                }
                Err(Fault::Invalid(reason)) => Err((reason, snapshot)),
                Err(other) => panic!("unexpected fault {other:?}"),
            });
        }
        outcomes
    }

    fn texts(items: &[&[u8]]) -> Vec<Cell> {
        items.iter().map(|text| Cell::S(text.to_vec())).collect()
    }

    #[test]
    fn product_tokenizer_keeps_comment_state_and_skips_cells_past_the_arrays() {
        use crate::ybn::VariableInitial::{Integer, StringExpression};
        let outcomes = product_lines(
            [StringExpression(&[]), Integer(-1), Integer(0)],
            &[b"a /* x\r", b"y */b c d e\r"],
        );
        // The first line leaves -1 kinds after its two tokens; the stored
        // state continues the comment into the second line.
        assert_eq!(
            outcomes[0],
            Ok((
                Cell::I(2),
                texts(&[b"a", b"\r", b"", b"", b""]),
                vec![
                    Cell::I(32),
                    Cell::I(0),
                    Cell::I(-1),
                    Cell::I(-1),
                    Cell::I(-1)
                ],
                Cell::I(1),
            ))
        );
        // The fifth token has no cell: cell 4 keeps the default in both arrays.
        assert_eq!(
            outcomes[1],
            Ok((
                Cell::I(5),
                texts(&[b"b", b"c", b"d", b"e", b""]),
                vec![
                    Cell::I(32),
                    Cell::I(32),
                    Cell::I(32),
                    Cell::I(32),
                    Cell::I(-1)
                ],
                Cell::I(0),
            ))
        );
    }

    #[test]
    fn product_tokenizer_converts_float_cells_and_rejects_strings() {
        use crate::ybn::VariableInitial::{Float, Integer, StringExpression};
        // A float state holds the comment by value and is stored back as a float.
        let outcomes = product_lines(
            [StringExpression(&[]), Float(0.0), Float(0.0)],
            &[b"a /* x\r", b"y */b\r", b"c\r"],
        );
        let kinds = |items: &[f64]| items.iter().map(|&kind| Cell::F(kind)).collect::<Vec<_>>();
        assert_eq!(
            outcomes[0],
            Ok((
                Cell::I(2),
                texts(&[b"a", b"\r", b"", b"", b""]),
                kinds(&[32.0, 0.0, 0.0, 0.0, 0.0]),
                Cell::F(1.0)
            ))
        );
        assert_eq!(
            outcomes[1],
            Ok((
                Cell::I(2),
                texts(&[b"b", b"\r", b"", b"", b""]),
                kinds(&[32.0, 16.0, 0.0, 0.0, 0.0]),
                Cell::F(0.0)
            ))
        );
        assert_eq!(
            outcomes[2].as_ref().map(|outcome| &outcome.3),
            Ok(&Cell::F(0.0))
        );
        // A negative stored state is nonzero, so the line is still a comment.
        let outcomes = product_lines([StringExpression(&[]), Integer(-1), Integer(-1)], &[b"a\r"]);
        assert_eq!(
            outcomes[0].as_ref().map(|outcome| (&outcome.0, &outcome.3)),
            Ok((&Cell::I(1), &Cell::I(-1)))
        );
        // A float state is read like an integer operand: 0.5 truncates and NaN
        // reads as zero, so neither line is a comment.
        for state in [0.5, f64::NAN] {
            let outcomes = product_lines(
                [StringExpression(&[]), Integer(-1), Float(state)],
                &[b"a\r"],
            );
            assert_eq!(
                outcomes[0].as_ref().map(|outcome| (&outcome.0, &outcome.3)),
                Ok((&Cell::I(2), &Cell::F(0.0)))
            );
        }
        // `//` leaves the stored state alone, so 0.5 survives the line.
        let outcomes = product_lines(
            [StringExpression(&[]), Integer(-1), Float(0.5)],
            &[b"a // b\r"],
        );
        assert_eq!(
            outcomes[0].as_ref().map(|outcome| (&outcome.0, &outcome.3)),
            Ok((&Cell::I(2), &Cell::F(0.5)))
        );
        for (types, reason) in [
            (
                [StringExpression(&[]), StringExpression(&[]), Integer(0)],
                "PRODUCT integer destination",
            ),
            (
                [Integer(0), Integer(-1), Integer(0)],
                "PRODUCT token text destination",
            ),
            (
                [StringExpression(&[]), Integer(-1), StringExpression(&[])],
                "PRODUCT comment state type",
            ),
        ] {
            let outcomes = product_lines(types, &[b"a\r"]);
            assert_eq!(
                outcomes[0].as_ref().err().map(|error| error.0),
                Some(reason)
            );
        }
        // Native writes a token's kind before its text, so a bad text array
        // fails after the kind cell is written. Neither LET nor PINT3 is stored.
        let outcomes = product_lines([Integer(0), Integer(-1), Float(0.5)], &[b"\r"]);
        assert_eq!(
            outcomes[0],
            Err((
                "PRODUCT token text destination",
                (
                    Cell::I(0),
                    vec![Cell::I(0); 5],
                    vec![
                        Cell::I(16),
                        Cell::I(-1),
                        Cell::I(-1),
                        Cell::I(-1),
                        Cell::I(-1)
                    ],
                    Cell::F(0.5)
                )
            ))
        );
    }

    #[test]
    fn product_tokenizer_without_pint3_starts_each_line_outside_a_comment() {
        use crate::ybn::VariableInitial::{Integer, StringExpression};
        let outcomes = product_calls(
            [StringExpression(&[]), Integer(-1), Integer(1)],
            &[b"a /* x\r", b"y */b c d e\r"],
            false,
        );
        assert_eq!(
            outcomes[0],
            Ok((
                Cell::I(2),
                texts(&[b"a", b"\r", b"", b"", b""]),
                vec![
                    Cell::I(32),
                    Cell::I(0),
                    Cell::I(-1),
                    Cell::I(-1),
                    Cell::I(-1)
                ],
                Cell::I(1)
            ))
        );
        assert_eq!(
            outcomes[1],
            Ok((
                Cell::I(8),
                texts(&[b"y", b"*", b"/", b"b", b""]),
                vec![
                    Cell::I(32),
                    Cell::I(16),
                    Cell::I(16),
                    Cell::I(32),
                    Cell::I(-1)
                ],
                Cell::I(1)
            ))
        );
    }

    #[test]
    fn product_tokenizer_stops_the_line_at_nul() {
        use crate::ybn::VariableInitial::{Integer, StringExpression};
        let outcomes = product_lines(
            [StringExpression(&[]), Integer(-1), Integer(0)],
            &[b"ab\0cd\r"],
        );
        // The open word is dropped at the end of the text, as in native.
        assert_eq!(
            outcomes[0].as_ref().map(|outcome| &outcome.0),
            Ok(&Cell::I(0))
        );
    }

    /// Counted tokens as (kind, text); a later write at the same index wins, as in native.
    fn tokens(text: &[u8], open: i64) -> (Vec<(i64, Vec<u8>)>, Option<i64>) {
        let (writes, count, comment) = writes(text, open);
        let mut cells = vec![(-1, Vec::new()); count + 1];
        for write in writes {
            match write {
                TokenWrite::Kind(index, kind) => cells[index].0 = kind,
                TokenWrite::Text(index, bytes) => cells[index].1 = bytes.to_vec(),
            }
        }
        cells.truncate(count);
        (cells, comment)
    }

    /// The writes in order, the count and the comment state to store.
    fn writes(text: &[u8], open: i64) -> (Vec<TokenWrite<'_>>, usize, Option<i64>) {
        let mut writes = Vec::new();
        let scan = scenario_tokens(text, open, |write| {
            writes.push(write);
            Ok(())
        })
        .unwrap();
        (writes, scan.count, scan.comment)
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
        // Words start at _ and . too; lead bytes are 0x81-0x9f and 0xe0-0xfc.
        let (cells, _) = tokens(
            b"_a .b \x80 \x81\x40 \x9f\x40 \xa0 \xdf \xe0\x40 \xfc\x40 \xfd\r",
            0,
        );
        assert_eq!(
            cells,
            row(&[
                (32, b"_a"),
                (32, b".b"),
                (16, b"\x80"),
                (32, b"\x81\x40"),
                (32, b"\x9f\x40"),
                (16, b"\xa0"),
                (16, b"\xdf"),
                (32, b"\xe0\x40"),
                (32, b"\xfc\x40"),
                (16, b"\xfd"),
                (16, b"\r"),
            ])
        );
    }

    #[test]
    fn scenario_tokens_keep_the_native_plus_branches() {
        // Native -=, *= and /= branches test '+' again, so they never match:
        // - starts a word, / continues one, and the rest are single bytes.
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
        assert_eq!(
            writes(b"y */", 1),
            (vec![TokenWrite::Text(0, b"y */")], 0, Some(0))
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
