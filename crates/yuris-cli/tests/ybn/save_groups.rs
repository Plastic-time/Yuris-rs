use super::{Temp, fixture, fs, integer, string, success, word};

#[derive(Clone, Copy)]
struct Variable {
    slot: u16,
    kind: u8,
    class: u8,
    array: bool,
}

fn variables(empty: bool) -> (Vec<u8>, Vec<Variable>) {
    let mut entries = Vec::new();
    for kind in 1..=3 {
        for class in 1..=4 {
            for array in [false, true] {
                entries.push(Variable {
                    slot: 1000 + entries.len() as u16,
                    kind,
                    class: if empty { 0 } else { class },
                    array,
                });
            }
        }
    }
    let mut bytes = (entries.len() as u16).to_le_bytes().to_vec();
    // File order differs from slot order. The producer must sort the slots.
    for variable in entries.iter().rev() {
        bytes.extend([1, variable.class, 0, 0]);
        bytes.extend(variable.slot.to_le_bytes());
        bytes.extend([variable.kind, u8::from(variable.array)]);
        if variable.array {
            bytes.extend(2u32.to_le_bytes());
        }
        match variable.kind {
            1 => bytes.extend(i64::from(variable.slot).to_le_bytes()),
            2 => bytes.extend((f64::from(variable.slot) / 16.0).to_le_bytes()),
            _ => {
                let value = string(&format!("initial-{}", variable.slot));
                bytes.extend((value.len() as u16).to_le_bytes());
                bytes.extend(value);
            }
        }
    }
    (bytes, entries)
}

fn place(variable: Variable, index: Option<i64>, whole: bool) -> Vec<u8> {
    let mut bytes = vec![
        if whole {
            b'v'
        } else if index.is_some() {
            b'V'
        } else {
            b'H'
        },
        3,
        0,
        if variable.kind == 3 { b'$' } else { b'@' },
    ];
    bytes.extend(variable.slot.to_le_bytes());
    if let Some(index) = index {
        bytes.extend(integer(index));
        bytes.extend(b")\x01\0\0");
    }
    bytes
}

fn changed(variable: Variable) -> Vec<u8> {
    match variable.kind {
        1 => integer(-i64::from(variable.slot) - 7),
        2 => [
            b"F\x08\0".as_slice(),
            &(-f64::from(variable.slot) / 16.0).to_le_bytes(),
        ]
        .concat(),
        _ => string(&format!("changed-{}", variable.slot)),
    }
}

fn expected(variable: Variable, restored: bool) -> String {
    match variable.kind {
        1 if restored => variable.slot.to_string(),
        1 => (-i64::from(variable.slot) - 7).to_string(),
        2 => ((if restored { 1.0 } else { -1.0 }) * f64::from(variable.slot) / 16.0).to_string(),
        _ => format!(
            "{}-{}",
            if restored { "initial" } else { "changed" },
            variable.slot
        ),
    }
}

fn round_trip(memory: bool, flags: &[&'static str], selected: (u8, u8), empty: bool) {
    round_trip_with_load_flags(memory, flags, selected, empty, &[]);
}

fn round_trip_with_load_flags(
    memory: bool,
    flags: &[&'static str],
    selected: (u8, u8),
    empty: bool,
    load_flags: &[(&'static str, i64)],
) {
    for version in [481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        let (bytes, variables) = variables(empty);
        vm.variables = Some(bytes);
        let mut fields = vec![("DNO", integer(1))];
        fields.extend(flags.iter().map(|&flag| (flag, integer(0))));
        let ignored = *variables.last().unwrap();
        fields.push(("SET", place(ignored, None, ignored.array)));
        vm.emit("SAVE", &fields);
        if memory {
            vm.emit("SAVE", &[("MEM", integer(0))]);
        } else {
            vm.emit("SAVE", &[("FILE", string("groups.sd"))]);
        }
        for &variable in &variables {
            vm.emit(
                "LET",
                &[
                    ("LET", place(variable, None, variable.array)),
                    ("SET", changed(variable)),
                ],
            );
            if variable.kind == 2 {
                vm.retype(2);
            }
        }
        let source = if memory {
            ("MEM", integer(0))
        } else {
            ("FILE", string("groups.sd"))
        };
        let mut fields = vec![source, ("DNO", integer(1))];
        for &(flag, value) in load_flags {
            vm.argument_flags.push(("LOAD", flag, 3));
            fields.push((flag, integer(value)));
        }
        vm.emit("LOAD", &fields);
        let mut output = String::new();
        for &variable in &variables {
            let restored = !empty && (variable.kind, variable.class) == selected;
            for index in 0..if variable.array { 2 } else { 1 } {
                vm.emit(
                    "_",
                    &[("", place(variable, variable.array.then_some(index), false))],
                );
                if variable.kind == 2 {
                    vm.retype(2);
                }
                output.push_str(&expected(variable, restored));
                output.push('\n');
            }
        }
        assert_eq!(
            success(vm.execute_version(version, false).0),
            output,
            "{version} {flags:?}"
        );
        if memory {
            continue;
        }
        let file = fs::read(folder.0.join("save/groups.sd")).unwrap();
        let outer = 0x1010;
        assert_eq!(word(&file, outer), 1);
        assert_eq!(&file[outer + 4..outer + 8], &[2, 1, 0, 0]);
        assert_eq!(word(&file, outer + 8) as usize, file.len() - outer - 16);
        let mut cursor = outer + 16;
        let mut raw_length = 0;
        let mut slots = Vec::new();
        while cursor < file.len() {
            assert_eq!(&file[cursor..cursor + 2], &[0, 1]);
            slots.push(u16::from_le_bytes(
                file[cursor + 2..cursor + 4].try_into().unwrap(),
            ));
            raw_length += 12 + word(&file, cursor + 8);
            cursor += 12 + word(&file, cursor + 4) as usize;
        }
        assert_eq!(cursor, file.len());
        assert_eq!(word(&file, outer + 12), raw_length);
        let wanted: Vec<_> = variables
            .iter()
            .filter(|var| !empty && (var.kind, var.class) == selected)
            .map(|var| var.slot)
            .collect();
        assert_eq!(slots, wanted);
    }
}

#[test]
fn file_group_load_flags_do_not_filter_or_initialize_other_slots() {
    for flag in ["G_INT2", "G_FLT2", "G_STR2", "G_INT3", "G_FLT3", "G_STR3"] {
        for value in [0, 1] {
            round_trip_with_load_flags(false, &["G_FLT4"], (2, 4), false, &[(flag, value)]);
        }
    }
}

#[test]
fn memory_group_load_flags_do_not_filter_or_initialize_other_slots() {
    for flag in ["G_INT2", "G_FLT2", "G_STR2", "G_INT3", "G_FLT3", "G_STR3"] {
        for value in [0, 1] {
            round_trip_with_load_flags(true, &["G_STR"], (3, 1), false, &[(flag, value)]);
        }
    }
}

#[test]
fn group_load_boolean_ranges_use_the_low_word() {
    round_trip_with_load_flags(
        false,
        &["G_INT3"],
        (1, 3),
        false,
        &[("G_STR2", i64::MIN), ("G_FLT3", 0x1_0000_0001)],
    );
}

#[test]
fn repeated_known_group_load_flags_do_not_select_the_save_group() {
    round_trip_with_load_flags(
        false,
        &["G_FLT2"],
        (2, 2),
        false,
        &[("G_INT", 0), ("G_INT", 1)],
    );
}

#[test]
fn ordinary_and_missing_records_remain_unsupported_with_group_flags() {
    for version in [481, 555] {
        for record in [1, 2] {
            let folder = Temp::new();
            let mut vm = fixture(&folder);
            super::set(&mut vm, 23);
            super::stage(&mut vm, 1);
            super::flush(&mut vm, "ordinary.sd");
            vm.emit(
                "LOAD",
                &[
                    ("FILE", string("ordinary.sd")),
                    ("DNO", integer(record)),
                    ("G_INT", integer(1)),
                ],
            );
            let output = vm.execute_version(version, false).0;
            assert!(!output.status.success(), "{version} record {record}");
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(error.contains("unsupported"), "{version}: {error}");
        }
    }
}

#[test]
fn duplicate_destinations_and_unknown_flags_do_not_bypass_group_load_limits() {
    for version in [481, 555] {
        for case in 0..5 {
            let folder = Temp::new();
            let mut vm = fixture(&folder);
            let (bytes, _) = variables(false);
            vm.variables = Some(bytes);
            for output in [("FILE", string("bounded.sd")), ("MEM", integer(0))] {
                vm.emit(
                    "SAVE",
                    &[("DNO", integer(1)), ("G_INT", integer(1)), output],
                );
            }
            let mut fields = vec![("DNO", integer(1)), ("G_INT", integer(1))];
            match case {
                0 => fields.extend([
                    ("FILE", string("bounded.sd")),
                    ("ID", string("a")),
                    ("ID", string("b")),
                ]),
                1 => fields.extend([
                    ("FILE", string("bounded.sd")),
                    ("IDNO", integer(0)),
                    ("IDNO", integer(1)),
                ]),
                2 => fields.extend([
                    ("FILE", string("bounded.sd")),
                    ("MEM", integer(0)),
                    ("MEM", integer(0)),
                ]),
                3 => fields.extend([
                    ("MEM", integer(0)),
                    ("FILE", string("bounded.sd")),
                    ("FILE", string("bounded.sd")),
                ]),
                _ => fields.extend([("FILE", string("bounded.sd")), ("G_UNKNOWN", integer(1))]),
            }
            vm.emit("LOAD", &fields);
            let output = vm.execute_version(version, false).0;
            assert!(
                !output.status.success(),
                "{version} case {case} bypassed the supported group-load input domain"
            );
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(
                error.contains("unsupported"),
                "{version} case {case}: {error}"
            );
        }
    }
}

#[test]
fn group_load_flag_expressions_are_checked_before_the_file_is_read() {
    for version in [481, 555] {
        for (expression, expected) in [
            (integer(-1), "range"),
            (integer(2), "range"),
            (b"H\x03\0@\xe8\xfd".to_vec(), "unresolved variable 65000"),
        ] {
            let folder = Temp::new();
            let mut vm = fixture(&folder);
            vm.argument_flags.push(("LOAD", "G_INT2", 3));
            vm.emit(
                "LOAD",
                &[
                    ("FILE", string("missing.sd")),
                    ("DNO", integer(1)),
                    ("G_INT2", expression),
                ],
            );
            let output = vm.execute_version(version, false).0;
            assert!(!output.status.success());
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(error.contains(expected), "{version}: {error}");
            assert!(!folder.0.join("save").exists());
        }
    }
}

fn cases() -> Vec<(Vec<&'static str>, (u8, u8))> {
    let mut cases = Vec::new();
    for (kind, flags) in [
        (1, ["G_INT", "G_INT2", "G_INT3", "G_INT4"]),
        (2, ["G_FLT", "G_FLT2", "G_FLT3", "G_FLT4"]),
        (3, ["G_STR", "G_STR2", "G_STR3", "G_STR4"]),
    ] {
        for (class, flag) in (1..=4).zip(flags) {
            cases.push((vec![flag], (kind, class)));
        }
    }
    cases.extend([
        (vec!["G_INT4", "G_FLT"], (2, 4)),
        (vec!["G_INT2", "G_STR4"], (3, 4)),
        (vec!["G_INT2", "G_FLT3", "G_STR"], (3, 3)),
    ]);
    cases
}

#[test]
fn file_groups_select_the_highest_class_and_type_intersection() {
    for (flags, selected) in cases() {
        round_trip(false, &flags, selected, false);
    }
}

#[test]
fn memory_groups_select_the_highest_class_and_type_intersection() {
    for (flags, selected) in cases() {
        round_trip(true, &flags, selected, false);
    }
}

#[test]
fn empty_groups_keep_their_kind_and_do_not_restore_unselected_slots() {
    for memory in [false, true] {
        round_trip(memory, &["G_INT"], (1, 1), true);
    }
}

#[test]
fn groups_use_the_current_type_and_preserve_the_declaration_class() {
    for version in [481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        let mut rows = vec![1, 0, 1, 2, 0, 0, 0xe8, 3, 1, 1];
        rows.extend(2u32.to_le_bytes());
        rows.extend(17i64.to_le_bytes());
        vm.variables = Some(rows);
        let value = Variable {
            slot: 1000,
            kind: 3,
            class: 2,
            array: true,
        };
        vm.emit(
            "STR",
            &[
                ("SET", place(value, Some(3), false)),
                ("SET", string("typed-array")),
            ],
        );
        vm.emit(
            "SAVE",
            &[
                ("DNO", integer(1)),
                ("G_STR2", integer(0)),
                ("MEM", integer(0)),
            ],
        );
        vm.emit(
            "LET",
            &[
                ("LET", place(value, None, true)),
                ("SET", string("changed")),
            ],
        );
        vm.emit("LOAD", &[("MEM", integer(0)), ("DNO", integer(1))]);
        for index in 0..3 {
            vm.emit("_", &[("", place(value, Some(index), false))]);
        }
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "typed-array\ntyped-array\ntyped-array\n"
        );
    }
}

fn live_group_pass(version: u32, restart: Option<i64>) -> Vec<(String, i64)> {
    use std::{collections::HashMap, io};
    use yuris_core::vm::{
        Host, INPUT_KEYS, InputFrame, Limits, Program, SaveStorage, Site, Stop, Time,
    };
    use yuris_core::ybn::{
        Command, CommandArgument, Commands, Label, Labels, Script, Variable, VariableInitial,
        VariableScope, Variables,
    };

    struct MemoryOnly;
    impl SaveStorage for MemoryOnly {
        fn read(&mut self, _: &[u8], _: usize) -> io::Result<Option<Vec<u8>>> {
            Err(io::Error::other("unexpected file read in MEM-only program"))
        }
        fn write(&mut self, _: &[u8], _: &[u8]) -> io::Result<()> {
            Err(io::Error::other(
                "unexpected file write in MEM-only program",
            ))
        }
    }
    struct ClockHost {
        storage: MemoryOnly,
        frames: usize,
        time: i64,
        words: Vec<(String, i64)>,
    }
    impl Host for ClockHost {
        fn word(&mut self, _: Site, text: &[u8]) -> io::Result<()> {
            self.words
                .push((String::from_utf8(text.to_vec()).unwrap(), self.time));
            Ok(())
        }
        fn real_time(&self) -> bool {
            true
        }
        fn poll_time(&mut self) -> io::Result<Option<Time>> {
            Ok(Some(Time {
                elapsed_ms: self.time,
                game_ms: self.time,
                system_ms: self.time,
            }))
        }
        fn save_storage(&mut self) -> Option<&mut dyn SaveStorage> {
            Some(&mut self.storage)
        }
        fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
            if self.frames == 8 {
                return Ok(None);
            }
            self.time = self.frames as i64 * 16;
            self.frames += 1;
            Ok(Some(InputFrame {
                time: Time {
                    elapsed_ms: self.time,
                    game_ms: self.time,
                    system_ms: self.time,
                },
                display_size: (800, 600),
                cursors: [(0, 0, false); 4],
                keys: [false; INPUT_KEYS],
                key_pressed: None,
                mouse_pressed: None,
                close_requested: false,
                maximize_requested: None,
                minimize_requested: None,
            }))
        }
    }
    let definition = |name: &'static [u8], names: &[&'static [u8]]| Command {
        name,
        arguments: names
            .iter()
            .map(|&name| CommandArgument {
                name,
                type_code: 0,
                flags: 0,
            })
            .collect(),
    };
    let mut tail = vec![0; 37];
    tail.extend(0..=255);
    let commands = Commands {
        reserved: 0,
        commands: vec![
            definition(b"TASK", &[b"ID", b"#", b"Z", b"RESTART"]),
            definition(b"WAIT", &[b"FRAME"]),
            definition(b"_", &[b""]),
            definition(b"SAVE", &[b"DNO", b"G_INT", b"MEM"]),
            definition(b"LOAD", &[b"MEM", b"DNO"]),
            definition(b"END", &[]),
            definition(b"TASKEND", &[b"ID"]),
        ],
        trailing: &tail,
    };
    let mut statements = vec![
        (
            3u8,
            vec![(0u16, integer(1)), (1, integer(0)), (2, integer(0))],
        ),
        (
            0,
            vec![
                (0, string("worker")),
                (1, string("worker")),
                (2, integer(-1)),
            ],
        ),
        (4, vec![(0, integer(0)), (1, integer(1))]),
        (2, vec![(0, string("main"))]),
        (5, vec![]),
    ];
    let worker = statements.len() as u32;
    if let Some(value) = restart {
        statements.push((0, vec![(0, string("worker")), (3, integer(value))]));
    }
    statements.extend([
        (2, vec![(0, string("worker"))]),
        (6, vec![(0, string("worker"))]),
    ]);
    let mut code = Vec::new();
    let mut args = Vec::new();
    let mut data = Vec::new();
    for (opcode, fields) in statements {
        code.push([opcode, fields.len() as u8, 0, 0]);
        for (field, value) in fields {
            let kind = if value.first() == Some(&b'M') { 3 } else { 1 };
            args.push((field, kind, value.len() as u32, data.len() as u32));
            data.extend(value);
        }
    }
    let mut bytes = crate::script_with_arguments(&code, args.into_iter(), &data);
    bytes[4..8].copy_from_slice(&version.to_le_bytes());
    let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(crate::KEY)).unwrap())]);
    let labels = Labels {
        buckets: [0; 256],
        labels: [(b"SYSTEM_START".as_slice(), 0), (b"worker", worker)]
            .into_iter()
            .map(|(name, instruction)| Label {
                name,
                checksum: 0,
                instruction,
                script_id: 1,
                if_depth: 0,
                loop_depth: 0,
            })
            .collect(),
    };
    let variables = Variables {
        variables: vec![Variable {
            scope: VariableScope::Global,
            extension: 1,
            script_id: 0,
            slot: 1000,
            dimensions: vec![],
            initial: VariableInitial::Integer(17),
        }],
    };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    let mut host = ClockHost {
        storage: MemoryOnly,
        frames: 0,
        time: 0,
        words: vec![],
    };
    assert_eq!(
        program.run(&mut host, Limits::default()).unwrap(),
        Stop::End
    );
    host.words
}

#[test]
fn group_load_yields_the_pass_before_the_next_input_tick() {
    for version in [481, 555] {
        assert_eq!(
            live_group_pass(version, None),
            vec![("worker".into(), 0), ("main".into(), 16)],
            "{version}"
        );
    }
}

#[test]
fn a_restart_resumes_group_load_in_the_same_tick_even_with_zero_value() {
    for version in [481, 555] {
        for value in [0, 1] {
            assert_eq!(
                live_group_pass(version, Some(value)),
                vec![("worker".into(), 0), ("main".into(), 0)],
                "{version} {value}"
            );
        }
    }
}
