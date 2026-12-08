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
