use super::*;

fn header(kind: Kind) -> Vec<u8> {
    let mut bytes = kind.magic().as_bytes().to_vec();
    bytes.extend(481u32.to_le_bytes());
    bytes
}

fn commands() -> Vec<u8> {
    let mut bytes = header(Kind::Commands);
    bytes.extend(7u32.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(
        b"WORD\0\x01\0\x03\0LET\0\x01V\0\x00\x02IF\0\0END\0\0RETURNCODE\0\0INT\0\0S_INT\0\0",
    );
    bytes
}

fn descriptor(id: u16, kind: u8, assignment: u8, size: u32, offset: u32) -> [u8; 12] {
    let [i, j] = id.to_le_bytes();
    let [a, b, c, d] = size.to_le_bytes();
    let [e, f, g, h] = offset.to_le_bytes();
    [i, j, kind, assignment, a, b, c, d, e, f, g, h]
}

fn set_version(bytes: &mut [u8], version: u32) {
    bytes[4..8].copy_from_slice(&version.to_le_bytes());
}

fn inline_code(version: u32, code: &[u8], resources: &[u8], key: u32) -> Vec<u8> {
    let mut bytes = header(Kind::Script);
    set_version(&mut bytes, version);
    bytes.extend((code.len() as u32).to_le_bytes());
    bytes.extend((resources.len() as u32).to_le_bytes());
    bytes.extend((32 + code.len() as u32).to_le_bytes());
    bytes.resize(32, 0);
    let mask = key.to_le_bytes();
    for section in [code, resources] {
        bytes.extend(
            section
                .iter()
                .zip(mask.iter().cycle())
                .map(|(byte, key)| byte ^ key),
        );
    }
    bytes
}

#[test]
fn inline_branches_use_record_boundaries_and_return_codes_keep_raw_metadata() {
    let commands_data = commands();
    let commands = Commands::read(&commands_data).unwrap();
    for version in [247, 290] {
        let script = |target: u32, return_type: u8| {
            let mut code = vec![0, 1, 7, 0, 0, 0];
            code.extend(descriptor(0, 0, 0, 3, 0));
            code.extend([2, 1, 8, 0, 0, 0]);
            code.extend(descriptor(1, 0, 0, target, 3));
            let upper = if return_type == 0 { 0 } else { 0x89 };
            code.extend([4, 1, 9, 0, 0, 0, 5, 0, return_type, upper]);
            if version == 290 {
                code.extend(17u32.to_le_bytes());
            }
            code.extend([3, 0, 11, 0, 0, 0]);
            let end = code.len() as u32;
            (inline_code(version, &code, b"abc", 0x4321_abcd), end)
        };
        let (_, end) = script(0, 0);
        for target in [18, 36, end - 6, end] {
            assert!(Script::read(script(target, 0).0, &commands, None).is_ok());
        }
        for target in [7, 37, end - 1] {
            assert!(matches!(
                Script::read(script(target, 0).0, &commands, None),
                Err(Error::Invalid { offset: 50, .. })
            ));
        }
        let decoded = Script::read(script(36, 0xab).0, &commands, None).unwrap();
        let metadata = &decoded.arguments(&decoded.instructions()[2])[0];
        assert_eq!(metadata.kind, ArgumentKind::Descriptor);
        assert_eq!(
            (metadata.id, metadata.value_type, metadata.assignment),
            (5, 0xab, 0x89)
        );
        assert_eq!(metadata.size, if version == 290 { 17 } else { 0 });
    }
}

#[test]
fn reads_interleaved_scripts_with_versioned_return_descriptors_and_byte_addresses() {
    let commands_data = commands();
    let commands = Commands::read(&commands_data).unwrap();
    for (version, return_width) in [(247, 4), (290, 8)] {
        let target = 42 + return_width;
        let mut code = vec![0, 1, 7, 0, 0, 0];
        code.extend(descriptor(0, 0, 0, 3, 0));
        code.extend([2, 1, 8, 0, 0, 0]);
        code.extend(descriptor(1, 0, 0, target, 3));
        code.extend([4, 1, 9, 0, 0, 0, 5, 0, 0, 0]);
        if version == 290 {
            code.extend(17u32.to_le_bytes());
        }
        code.extend([3, 0, 11, 0, 0, 0]);
        let mut sample = inline_code(version, &code, b"abc", 0x4321_abcd);
        let header = ScriptHeader::read(&sample).unwrap();
        assert_eq!(header.instruction_count, None);
        assert_eq!(header.version, version);
        assert_eq!(header.resource_offset(), 32 + code.len() as u64);
        let script = Script::read(sample.clone(), &commands, None).unwrap();
        assert_eq!(script.key, Some(0x4321_abcd));
        let instructions = script.instructions();
        assert_eq!(
            instructions.iter().map(|i| i.line).collect::<Vec<_>>(),
            [7, 8, 9, 11]
        );
        let word = &script.arguments(&instructions[0])[0];
        assert_eq!(script.argument_bytes(word), Some(b"abc".as_slice()));
        let branch = &script.arguments(&instructions[1])[0];
        assert_eq!(branch.kind, ArgumentKind::Branch);
        assert_eq!(script.instruction_address(&instructions[3]), target);
        assert_eq!(
            script.branch_byte_offset(branch.size),
            instructions[3].offset
        );
        let argument = &script.arguments(&instructions[2])[0];
        assert_eq!(argument.kind, ArgumentKind::Descriptor);
        assert_eq!(argument.size, if version == 290 { 17 } else { 0 });
        sample[16] ^= 1;
        assert!(matches!(
            ScriptHeader::read(&sample),
            Err(Error::Invalid { .. })
        ));
    }
}

#[test]
fn optional_companion_fields_follow_the_version_profiles() {
    for (version, dimensions_offset, caption_offset, extension) in [
        (247, 20, 48, false),
        (290, 16, 64, false),
        (500, 16, 64, false),
        (555, 16, 76, true),
    ] {
        let mut bytes = header(Kind::Variables);
        set_version(&mut bytes, version);
        bytes.extend([1, 0, 1]);
        if extension {
            bytes.push(2);
        }
        bytes.extend([0, 0, 7, 0, 1, 0]);
        bytes.extend(25i64.to_le_bytes());
        let vars = Variables::read(&bytes).unwrap();
        assert_eq!(vars.variables[0].slot, 7);
        assert_eq!(vars.variables[0].extension, if extension { 2 } else { 0 });
        assert_eq!(vars.variables[0].initial, VariableInitial::Integer(25));

        let mut index = header(Kind::Index);
        set_version(&mut index, version);
        for word in [1u32, 0, 3] {
            index.extend(word.to_le_bytes());
        }
        index.extend(b"src");
        index.extend(0u64.to_le_bytes());
        for word in [8u32, 9] {
            index.extend(word.to_le_bytes());
        }
        if extension {
            index.extend(10u32.to_le_bytes());
        }
        let scripts = ScriptIndex::read(&index).unwrap();
        assert_eq!(scripts.scripts[0].labels, 9);
        assert_eq!(scripts.scripts[0].texts, extension.then_some(10));

        let mut config = header(Kind::Config);
        set_version(&mut config, version);
        config.resize(dimensions_offset, 0);
        config.extend(800u32.to_le_bytes());
        config.extend(600u32.to_le_bytes());
        config.resize(caption_offset, 0);
        config.extend(b"\x04\0demo");
        let config = Config::read(&config).unwrap();
        assert_eq!(
            (config.width, config.height, config.caption),
            (800, 600, b"demo".as_slice())
        );
        assert_eq!(
            matches!(config.settings, ConfigSettings::Structured { .. }),
            extension
        );
    }
}

fn bytecode(
    code: &[[u8; 4]],
    args: &[[u8; 12]],
    resources: &[u8],
    lines: &[u32],
    key: u32,
) -> Vec<u8> {
    let mut bytes = header(Kind::Script);
    let code_bytes = code.as_flattened();
    let arg_bytes = args.as_flattened();
    let line_bytes: Vec<u8> = lines.iter().flat_map(|line| line.to_le_bytes()).collect();
    let parts = [code_bytes, arg_bytes, resources, line_bytes.as_slice()];
    bytes.extend((code.len() as u32).to_le_bytes());
    for part in parts {
        bytes.extend((part.len() as u32).to_le_bytes());
    }
    bytes.extend([0; 4]);
    let mask = key.to_le_bytes();
    for part in parts {
        bytes.extend(
            part.iter()
                .zip(mask.iter().cycle())
                .map(|(byte, key)| byte ^ key),
        );
    }
    bytes
}

#[test]
fn recovers_nonzero_and_plaintext_keys_and_decodes_all_sections() {
    let data = commands();
    let commands = Commands::read(&data).unwrap();
    let code = [[0, 1, 0, 0], [1, 1, 0x08, 0x80], [3, 0, 0, 0]];
    let args = [descriptor(0, 0, 0, 3, 0), descriptor(0, 1, 1, 4, 3)];
    let resources = b"\x82\xa0\x0aB\x01\0\xff";
    for (version, key) in [(481, 0), (500, 0x1234_abcd), (555, 0xfedc_5678)] {
        let mut bytes = bytecode(&code, &args, resources, &[7, 12, 12], key);
        set_version(&mut bytes, version);
        assert_eq!(
            Header::read(&bytes).unwrap(),
            Header {
                kind: Kind::Script,
                version
            }
        );
        assert_eq!(ScriptHeader::derive_key(&bytes).unwrap(), Some(key));
        let script = Script::read(bytes, &commands, None).unwrap();
        assert_eq!(script.key, Some(key));
        assert_eq!(script.header.line_bytes, 12);
        assert_eq!(script.sections()[0], code.as_flattened());
        assert_eq!(script.sections()[1], args.as_flattened());
        assert_eq!(script.sections()[2], resources);
        assert_eq!(
            script.sections()[3],
            &[7, 0, 0, 0, 12, 0, 0, 0, 12, 0, 0, 0]
        );
        let ins = script.instructions();
        assert_eq!(ins[0].offset, 32);
        assert_eq!(ins[1].offset, 36);
        assert_eq!(ins[1].extra, 0x8008);
        assert_eq!(ins[2].line, 12);
        let word = &script.arguments(&ins[0])[0];
        assert_eq!(word.kind, ArgumentKind::Text);
        assert_eq!(script.argument_bytes(word).unwrap(), b"\x82\xa0\x0a");
        let value = &script.arguments(&ins[1])[0];
        assert_eq!(
            (value.kind, value.assignment),
            (ArgumentKind::Expression, 1)
        );
        assert_eq!(
            Expression::new(script.argument_bytes(value).unwrap())
                .next()
                .unwrap()
                .unwrap(),
            Token::Integer(-1)
        );
        assert!(script.arguments(&ins[2]).is_empty());
    }
}

#[test]
fn reads_branch_and_return_metadata_separately_from_resource_slices() {
    let data = commands();
    let commands = Commands::read(&data).unwrap();
    let code = [[2, 1, 0, 0], [4, 1, 0, 0], [5, 1, 0, 0], [3, 0, 0, 0]];
    let args = [
        descriptor(1, 0, 0, 3, 6),
        descriptor(25, 0, 0, 1, u32::MAX),
        descriptor(0, 0, 0, 6, 0),
    ];
    let data = bytecode(&code, &args, b"H\x03\0@\x07\0", &[5, 6, 7, 8], 42);
    let script = Script::read(data, &commands, Some(42)).unwrap();
    let ins = script.instructions();
    for (i, kind) in [
        ArgumentKind::Branch,
        ArgumentKind::Descriptor,
        ArgumentKind::Expression,
    ]
    .into_iter()
    .enumerate()
    {
        let argument = &script.arguments(&ins[i])[0];
        assert_eq!(argument.kind, kind);
        if kind == ArgumentKind::Expression {
            assert_eq!(
                script.argument_bytes(argument),
                Some(b"H\x03\0@\x07\0".as_slice())
            );
        } else {
            assert!(script.argument_bytes(argument).is_none());
        }
    }
    assert_eq!(script.arguments(&ins[0])[0].size, 3);
    assert_eq!(script.arguments(&ins[1])[0].offset, u32::MAX);
}

#[test]
fn reports_faulty_records_at_their_start() {
    let data = commands();
    let commands = Commands::read(&data).unwrap();
    let opcode = bytecode(&[[3, 0, 0, 0], [255, 0, 0, 0]], &[], b"", &[1, 2], 0);
    let slice = bytecode(&[[0, 1, 0, 0]], &[descriptor(0, 0, 0, 2, 0)], b"x", &[1], 0);
    for (bytes, expected) in [(opcode, 0x24), (slice, 0x24)] {
        match Script::read(bytes, &commands, Some(0)) {
            Err(Error::Invalid { offset, .. }) => assert_eq!(offset, expected),
            other => panic!("expected an invalid record, got {other:?}"),
        }
    }
}

#[test]
fn rejects_a_derived_key_that_does_not_match_the_argument_counts() {
    let args = [descriptor(0, 0, 0, 1, 0)];
    let good = bytecode(
        &[[0, 1, 0, 0], [3, 0, 0, 0]],
        &args,
        b"x",
        &[1, 2],
        0x55aa_33cc,
    );
    assert_eq!(ScriptHeader::derive_key(&good).unwrap(), Some(0x55aa_33cc));
    let bad = bytecode(
        &[[0, 1, 0, 0], [3, 1, 0, 0]],
        &args,
        b"x",
        &[1, 2],
        0x55aa_33cc,
    );
    assert!(matches!(
        ScriptHeader::derive_key(&bad),
        Err(Error::Invalid { offset: 40, .. })
    ));
}

#[test]
fn decodes_type_zero_declaration_operands_as_checked_expressions() {
    let data = commands();
    let commands = Commands::read(&data).unwrap();
    let resources = b"H\x03\0@\x07\0";
    let code = [[6, 1, 0, 0]];
    let data = bytecode(&code, &[descriptor(0, 0, 0, 6, 0)], resources, &[1], 9);
    let script = Script::read(data, &commands, Some(9)).unwrap();
    let operand = &script.arguments(&script.instructions()[0])[0];
    assert_eq!(operand.kind, ArgumentKind::Expression);
    assert_eq!(script.argument_bytes(operand), Some(resources.as_slice()));
    let data = bytecode(&code, &[descriptor(0, 0, 0, 7, 0)], resources, &[1], 9);
    assert!(matches!(
        Script::read(data, &commands, Some(9)),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn treats_a_zero_branch_size_as_no_destination() {
    let data = commands();
    let commands = Commands::read(&data).unwrap();
    let code = [[2, 2, 0, 0], [3, 0, 0, 0]];
    let args = [descriptor(0, 0, 0, 0, 0x1fb), descriptor(0, 0, 0, 1, 0)];
    let data = bytecode(&code, &args, &[0; 0x1fb], &[1, 2], 7);
    let script = Script::read(data, &commands, Some(7)).unwrap();
    let branches = script.arguments(&script.instructions()[0]);
    assert_eq!(branches[0].kind, ArgumentKind::Branch);
    assert_eq!(branches[0].branch_target(), None);
    assert_eq!(branches[0].offset, 0x1fb);
    assert_eq!(branches[1].branch_target(), Some(1));
    let word = descriptor(0, 0, 0, 3, 0);
    let data = bytecode(&[[0, 1, 0, 0]], &[word], b"abc", &[1], 7);
    let script = Script::read(data, &commands, Some(7)).unwrap();
    assert_eq!(
        script.arguments(&script.instructions()[0])[0].branch_target(),
        None
    );
}

#[test]
fn supports_empty_scripts_and_uses_a_companion_key_for_argumentless_instructions() {
    let data = commands();
    let commands = Commands::read(&data).unwrap();
    let empty = Script::read(bytecode(&[], &[], b"", &[], 0), &commands, None).unwrap();
    assert!(empty.instructions().is_empty());
    assert_eq!(empty.key, None);
    let resource_only = bytecode(&[], &[], b"x", &[], 42);
    assert!(matches!(
        Script::read(resource_only, &commands, None),
        Err(Error::MissingKey)
    ));
    let bytes = bytecode(&[[3, 0, 0, 0]], &[], b"", &[10], 0xff33_7788);
    assert_eq!(ScriptHeader::derive_key(&bytes).unwrap(), None);
    assert!(matches!(
        Script::read(bytes.clone(), &commands, None),
        Err(Error::MissingKey)
    ));
    let script = Script::read(bytes, &commands, Some(0xff33_7788)).unwrap();
    assert_eq!(
        (
            script.instructions()[0].opcode,
            script.instructions()[0].line
        ),
        (3, 10)
    );
}

#[test]
fn rejects_malformed_ystb_headers_and_descriptors() {
    let data = commands();
    let commands = Commands::read(&data).unwrap();
    let code = [[0, 1, 0, 0]];
    let bytes = bytecode(&code, &[descriptor(0, 0, 0, 1, 0)], b"x", &[2], 0);
    for size in 0..bytes.len() {
        assert!(ScriptHeader::read(&bytes[..size]).is_err(), "prefix {size}");
    }
    let mut invalid = bytes.clone();
    invalid[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        ScriptHeader::read(&invalid),
        Err(Error::Invalid { .. })
    ));
    let mut invalid = bytes;
    invalid[4..8].copy_from_slice(&999u32.to_le_bytes());
    assert_eq!(Header::read(&invalid).unwrap().version, 999);
    assert!(matches!(
        ScriptHeader::read(&invalid),
        Err(Error::UnsupportedVersion(999))
    ));

    for invalid in [
        bytecode(&code, &[descriptor(0, 0, 0, 1, u32::MAX)], b"x", &[2], 0),
        bytecode(&code, &[], b"x", &[2], 0),
        bytecode(&[[0, 0, 0, 0]], &[descriptor(0, 0, 0, 1, 0)], b"x", &[2], 0),
        bytecode(&[[255, 0, 0, 0]], &[], b"", &[2], 0),
        bytecode(&[[2, 1, 0, 0]], &[descriptor(0, 0, 0, 2, 0)], b"", &[2], 0),
    ] {
        assert!(Script::read(invalid, &commands, Some(0)).is_err());
    }
}

#[test]
fn decodes_expression_literals_operators_and_references_with_raw_fallback() {
    let bytes =
        b"B\x01\0\xffW\x02\0\x34\x12M\x04\0'\x83\x5c'H\x03\0$\xfe\0+\0\0)\x01\0\0\0\x01\0\x77";
    let tokens = Expression::new(bytes)
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        tokens,
        [
            Token::Integer(-1),
            Token::Integer(0x1234),
            Token::String {
                bytes: b"\x83\x5c",
                delimiter: b'\''
            },
            Token::Variable {
                form: VariableForm::Scalar,
                prefix: b'$',
                slot: 0xfe
            },
            Token::Operator("+"),
            Token::Operator("index"),
            Token::Raw {
                opcode: 0,
                payload: b"\x77"
            },
        ]
    );
    let mut truncated = Expression::new(b"M\xff\xff\"");
    assert!(matches!(
        truncated.next(),
        Some(Err(Error::Truncated { .. }))
    ));
    assert!(truncated.next().is_none());
}

#[test]
fn reads_yscm_names_type_bytes_and_opaque_trailer() {
    let mut bytes = commands();
    bytes.extend(b"extension");
    let table = Commands::read(&bytes).unwrap();
    let command = table.get(1).unwrap();
    assert_eq!(command.name, b"LET");
    let argument = &command.arguments[0];
    assert_eq!(
        (argument.name, argument.type_code, argument.flags),
        (b"V".as_slice(), 0, 2)
    );
    assert_eq!(table.trailing, b"extension");
    assert!(table.get(7).is_none());
    bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Commands::read(&bytes).is_err());
    assert!(matches!(Labels::read(&bytes), Err(Error::WrongKind { .. })));
}

#[test]
fn reads_label_buckets_locations_and_depths() {
    let mut bytes = header(Kind::Labels);
    bytes.extend(1u32.to_le_bytes());
    bytes.extend([0; 1024]);
    bytes.extend(b"\x04mark");
    bytes.extend(0x0102_0304u32.to_le_bytes());
    bytes.extend(7u32.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend([3, 4]);
    let table = Labels::read(&bytes).unwrap();
    let label = &table.labels[0];
    assert_eq!(
        (label.name, label.script_id, label.instruction),
        (b"mark".as_slice(), 2, 7)
    );
    assert_eq!(
        (label.checksum, label.if_depth, label.loop_depth),
        (0x0102_0304, 3, 4)
    );
    assert_eq!(table.buckets[44], 0);
    assert!(Labels::read(&bytes[..bytes.len() - 1]).is_err());
}

#[test]
fn reads_variable_scope_dimensions_and_initializers() {
    let mut bytes = header(Kind::Variables);
    bytes.extend(3u16.to_le_bytes());
    bytes.extend([1, 1, 0, 0, 7, 0, 1, 1]);
    bytes.extend(5u32.to_le_bytes());
    bytes.extend((-9i64).to_le_bytes());
    bytes.extend([2, 0, 3, 0, 8, 0, 2, 0]);
    bytes.extend(1.25f64.to_le_bytes());
    bytes.extend([3, 2, 2, 0, 10, 0, 3, 0]);
    let expression = b"M\x03\0\"X\"";
    bytes.extend((expression.len() as u16).to_le_bytes());
    bytes.extend(expression);
    let table = Variables::read(&bytes).unwrap();
    let var = &table.variables[0];
    assert_eq!(
        (var.scope, var.slot, var.extension),
        (VariableScope::Global, 7, 1)
    );
    assert_eq!(var.dimensions, [5]);
    assert_eq!(var.initial, VariableInitial::Integer(-9));
    assert_eq!(table.variables[1].script_id, 3);
    assert_eq!(table.variables[1].initial, VariableInitial::Float(1.25));
    assert_eq!(
        table.variables[2].initial,
        VariableInitial::StringExpression(expression)
    );
    bytes[10] = 0xff;
    assert!(Variables::read(&bytes).is_err());
}

#[test]
fn reads_errors_counts_config_and_script_index() {
    let mut raw = header(Kind::Errors);
    raw.extend([1, 0, 0, 0, 0, 0, 0, 0, 15, 0, 0, 0]);
    raw.extend(b"example\0");
    assert_eq!(
        ErrorMessages::read(&raw).unwrap().messages,
        [(15, b"example".as_slice())]
    );
    raw.pop();
    assert!(ErrorMessages::read(&raw).is_err());

    let mut raw = header(Kind::Counts);
    raw.extend([7, 0, 0, 0, 4, 0, 0, 0]);
    assert_eq!(
        GlobalCounts::read(&raw).unwrap(),
        GlobalCounts {
            variables: 7,
            texts: 4
        }
    );

    let mut raw = header(Kind::Config);
    for word in [0u32, 1, 800, 600, 1] {
        raw.extend(word.to_le_bytes());
    }
    raw.extend([0; 48]);
    raw.extend(b"\x03\0Demo");
    let config = Config::read(&raw).unwrap();
    assert_eq!(
        (config.width, config.height, config.caption, config.trailing),
        (800, 600, b"Dem".as_slice(), b"o".as_slice())
    );
    assert!(Config::read(&raw[..80]).is_err());

    let mut raw = header(Kind::Index);
    let name = b"folder\\main.yst";
    for word in [1u32, 13, name.len() as u32] {
        raw.extend(word.to_le_bytes());
    }
    raw.extend(name);
    raw.extend(8u64.to_le_bytes());
    for word in [6u32, 2, 15] {
        raw.extend(word.to_le_bytes());
    }
    let table = ScriptIndex::read(&raw).unwrap();
    let entry = &table.scripts[0];
    assert_eq!(
        (
            entry.id,
            entry.source_path,
            entry.modified,
            entry.variables,
            entry.labels,
            entry.texts
        ),
        (13, name.as_slice(), 8, 6, 2, Some(15))
    );
    assert_eq!(entry.folder(), b"folder");
    raw.pop();
    assert!(ScriptIndex::read(&raw).is_err());
}

#[test]
fn finds_a_script_folder_without_splitting_shift_jis_characters() {
    for (path, folder) in [
        (
            b"data\\script\\\x83\x5c\\a.yst".as_slice(),
            b"data\\script\\\x83\x5c".as_slice(),
        ),
        (b"\x95\x5ca.yst", b""),
        (b"a/b.yst", b"a"),
        (b"a.yst", b""),
    ] {
        let entry = ScriptIndexEntry {
            id: 0,
            source_path: path,
            modified: 0,
            variables: 0,
            labels: 0,
            texts: Some(0),
        };
        assert_eq!(entry.folder(), folder, "{path:x?}");
    }
    assert_eq!(
        ScriptIndexEntry::folders(b"data\x5c\x83\x5c/cgload").collect::<Vec<_>>(),
        [
            b"data\x5c\x83\x5c/cgload".as_slice(),
            b"data\x5c\x83\x5c",
            b"data",
            b""
        ]
    );
}
