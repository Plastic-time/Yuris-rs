use super::{Command, Temp, bundle, file, script_with_arguments, success, write_archive};
use std::fs;

#[derive(Default)]
pub(super) struct Fixture {
    commands: Vec<(&'static str, Vec<&'static str>)>,
    code: Vec<[u8; 4]>,
    args: Vec<(u16, u8, u32, u32)>,
    return_metadata: Vec<(usize, u32, u32)>,
    data: Vec<u8>,
    labels: Vec<(&'static str, u32)>,
    assignments: Vec<(usize, u8)>,
    // None keeps the original frame-1 capture default.
    pub(super) capture_frame: Option<usize>,
    // Captures at this line instead of a frame.
    capture_line: Option<usize>,
    pub(super) assets: Vec<(String, Vec<u8>)>,
    // Stored in the archive as ysbin/<name>.
    pub(super) packed: Vec<(&'static str, Vec<u8>)>,
    pub(super) argument_flags: Vec<(&'static str, &'static str, u8)>,
    pub(super) binary: Option<std::path::PathBuf>,
    pub(super) game_root: Option<std::path::PathBuf>,
    pub(super) export_root: Option<std::path::PathBuf>,
    pub(super) variables: Option<Vec<u8>>,
    // Follows the command table, as YSCM's messages and input map do.
    pub(super) command_tail: Vec<u8>,
}

impl Fixture {
    fn branch(&mut self, name: &'static str, end: u32) {
        self.emit(name, &[("", integer(2))]);
        if name == "IF" {
            self.args.push((0, 0, 0, 0));
            self.code.last_mut().unwrap()[1] += 1;
        }
        self.args.push((0, 0, end, 0));
        self.code.last_mut().unwrap()[1] += 1;
    }
    fn return_code(&mut self, line: u32, next_voice: u32) {
        self.emit("RETURNCODE", &[]);
        self.code.last_mut().unwrap()[1] = 1;
        self.return_metadata
            .push((self.args.len(), line, next_voice));
        self.args.push((0, 0, 0, 0));
    }

    /// Gives the last instruction's operands one type. The compiler types
    /// a floating expression 2, which selects the floating stack.
    pub(super) fn retype(&mut self, value_type: u8) {
        let count = usize::from(self.code.last().unwrap()[1]);
        let start = self.args.len() - count;
        for arg in &mut self.args[start..] {
            arg.1 = value_type;
        }
    }

    pub(super) fn emit(&mut self, name: &'static str, fields: &[(&'static str, Vec<u8>)]) {
        let opcode = self
            .commands
            .iter()
            .position(|c| c.0 == name)
            .unwrap_or_else(|| {
                self.commands.push((name, Vec::new()));
                self.commands.len() - 1
            });
        self.code.push([opcode as u8, fields.len() as u8, 0, 0]);
        for (field, bytes) in fields {
            let names = &mut self.commands[opcode].1;
            let id = names.iter().position(|n| n == field).unwrap_or_else(|| {
                names.push(field);
                names.len() - 1
            });
            let value_type = if bytes.first() == Some(&b'M') || bytes.get(3) == Some(&b'$') {
                3
            } else {
                1
            };
            self.args.push((
                id as u16,
                value_type,
                bytes.len() as u32,
                self.data.len() as u32,
            ));
            self.data.extend(bytes);
        }
    }

    fn run(self, render: bool) -> (String, Option<yuris_host::Pixels>) {
        self.run_version(481, render)
    }

    fn run_version(self, version: u32, render: bool) -> (String, Option<yuris_host::Pixels>) {
        let (output, pixels) = self.execute_version(version, render);
        (success(output), pixels)
    }

    pub(super) fn execute_version(
        mut self,
        version: u32,
        render: bool,
    ) -> (std::process::Output, Option<yuris_host::Pixels>) {
        let temporary = Temp::new();
        let game_root = self.game_root.take();
        let folder = game_root.as_deref().unwrap_or(&temporary.0).to_path_buf();
        let binary = self.binary.take();
        let export_root = self.export_root.take();
        let target = match self.capture_line {
            Some(line) => format!("line:{line}"),
            None => format!("frame:{}", self.capture_frame.unwrap_or(1)),
        };
        self.write_version(version, &folder);
        let mut command =
            Command::new(binary.unwrap_or_else(|| env!("CARGO_BIN_EXE_yuris").into()));
        command
            .arg(if render { "render" } else { "run" })
            .arg(&folder);
        command.env_remove("YURIS_SAVE_DIR");
        command.env_remove("YURIS_EXPORT_DIR");
        if let Some(root) = export_root {
            command.env("YURIS_EXPORT_DIR", root);
        }
        if game_root.is_some() {
            command.env("YURIS_SAVE_DIR", folder.join("save"));
        }
        let png = folder.join("frame.png");
        if render {
            command.arg("--at").arg(target).arg("--out").arg(&png);
        }
        let output = command.output().unwrap();
        let pixels = (render && output.status.success())
            .then(|| yuris_host::decode(&fs::read(png).unwrap()).unwrap());
        (output, pixels)
    }

    /// Writes the game for `version` into `folder`, which gets its archive
    /// at `pac/bn.ypf` and the assets around it.
    pub(super) fn write_version(mut self, version: u32, folder: &std::path::Path) {
        self.emit("END", &[]);
        let mut table = Vec::new();
        for (name, args) in &self.commands {
            table.extend(name.as_bytes());
            table.extend([0, args.len() as u8]);
            for arg in args {
                table.extend(arg.as_bytes());
                let flags = self
                    .argument_flags
                    .iter()
                    .find(|entry| (entry.0, entry.1) == (*name, *arg))
                    .map_or(0, |entry| entry.2);
                table.extend([0, 0, flags]);
            }
        }
        let inline = matches!(version, 247 | 290);
        assert!(!inline || self.return_metadata.is_empty() && self.assignments.is_empty());
        let mut script = if inline {
            let headers: Vec<_> = self.code.iter().map(|c| [c[0], c[1]]).collect();
            let (bytes, positions) = super::inline_script(version, &headers, self.args, &self.data);
            for label in &mut self.labels {
                label.1 = positions[label.1 as usize];
            }
            bytes
        } else {
            script_with_arguments(&self.code, self.args.into_iter(), &self.data)
        };
        for (index, line, voice) in self.return_metadata {
            let offset = 32 + 4 * self.code.len() + 12 * index;
            let raw = [line.to_le_bytes(), voice.to_le_bytes()].concat();
            for (target, (byte, key)) in script[offset..offset + 8]
                .iter_mut()
                .zip(raw.iter().zip(super::KEY.to_le_bytes().iter().cycle()))
            {
                *target = byte ^ key;
            }
        }
        for (index, assignment) in self.assignments {
            script[32 + 4 * self.code.len() + 12 * index + 3] ^= assignment;
        }
        script[4..8].copy_from_slice(&version.to_le_bytes());
        self.labels.insert(0, ("SYSTEM_START", 0));
        let modern = matches!(version, 481 | 555);
        let mut variables = vec![1, 0, 1, 0, 0, 0, 0xe8, 3, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        if !modern {
            variables.remove(3);
        }
        let variables = self.variables.unwrap_or(variables);
        let mut members = bundle(
            version,
            self.commands.len() as u32,
            &table,
            &self.labels,
            &variables,
            script,
        );
        members[0].1.extend(&self.command_tail);
        let mut config = file(b"YSCF");
        config[4..8].copy_from_slice(&version.to_le_bytes());
        config.resize(78, 0);
        config[16..20].copy_from_slice(&17u32.to_le_bytes());
        config[20..24].copy_from_slice(&11u32.to_le_bytes());
        if modern || version == 500 {
            members.push(("yscfg.ybn", config));
        }
        let mut index = file(b"YSTL");
        index[4..8].copy_from_slice(&version.to_le_bytes());
        index.extend(1u32.to_le_bytes());
        index.extend(1u32.to_le_bytes());
        index.extend(14u32.to_le_bytes());
        index.extend(b"source/main.ks");
        index.resize(index.len() + if modern { 20 } else { 16 }, 0);
        members.push(("yst_list.ybn", index));
        fs::create_dir(folder.join("pac")).unwrap();
        members.append(&mut self.packed);
        write_archive(&folder.join("pac/bn.ypf"), &members);
        for (name, bytes) in self.assets {
            let path = folder.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }
}

pub(super) fn integer(value: i64) -> Vec<u8> {
    [b"L\x08\0".as_slice(), &value.to_le_bytes()].concat()
}

pub(super) fn string(value: &str) -> Vec<u8> {
    string_bytes(value.as_bytes())
}

fn string_bytes(value: &[u8]) -> Vec<u8> {
    [
        vec![b'M'],
        ((value.len() + 2) as u16).to_le_bytes().to_vec(),
        vec![b'"'],
        value.to_vec(),
        vec![b'"'],
    ]
    .concat()
}

#[test]
fn timers_follow_native_pause_resume_and_version_gates() {
    let mut timer_warning = false;
    for version in [247, 290, 500, 481, 555] {
        let mut vm = Fixture::default();
        vm.emit("WAIT", &[("TIME", integer(250))]);
        for index in 1..=4 {
            vm.emit("_", &[("", cell(b'@', 1, index))]);
        }
        vm.emit(
            "SYSTEM",
            &[("TIMECOUNT2", integer(0)), ("TIMECOUNT3", integer(0))],
        );
        vm.emit("WAIT", &[("TIME", integer(250))]);
        for index in 1..=4 {
            vm.emit("_", &[("", cell(b'@', 1, index))]);
        }
        // Presence is processed in native field order, even with reversed operands.
        vm.emit(
            "SYSTEM",
            &[("TIMECOUNT3", integer(1)), ("TIMECOUNT2", integer(1))],
        );
        vm.emit("WAIT", &[("TIME", integer(250))]);
        for index in 1..=4 {
            vm.emit("_", &[("", cell(b'@', 1, index))]);
        }
        let (output, _) = vm.execute_version(version, false);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let expected = if matches!(version, 247 | 290) {
            "250\n0\n0\n0\n500\n0\n0\n0\n750\n0\n0\n0\n"
        } else {
            "250\n250\n250\n250\n500\n250\n250\n500\n250\n750\n750\n750\n"
        };
        assert_eq!(success(output), expected, "{version}");
        timer_warning |= stderr.contains("extended timers");
    }
    assert!(!timer_warning);
}

#[test]
fn timer_operands_are_captured_before_any_counter_changes() {
    for version in [500, 481, 555] {
        let mut vm = Fixture::default();
        vm.emit("WAIT", &[("TIME", integer(1))]);
        vm.emit(
            "SYSTEM",
            &[("TIMECOUNT2", integer(0)), ("TIMECOUNT3", integer(0))],
        );
        vm.emit("WAIT", &[("TIME", integer(1))]);
        vm.emit(
            "SYSTEM",
            &[("TIMECOUNT2", integer(1)), ("TIMECOUNT3", cell(b'@', 1, 1))],
        );
        for index in 1..=4 {
            vm.emit("_", &[("", cell(b'@', 1, index))]);
        }
        assert_eq!(
            vm.run_version(version, false).0,
            "1\n2\n1\n2\n",
            "{version}"
        );
    }
}

#[test]
fn timer_reads_wrap_as_unsigned_32_bit_values() {
    for version in [247, 290, 500, 481, 555] {
        let mut vm = Fixture::default();
        vm.emit("WAIT", &[("TIME", integer(0x1_0000_0001))]);
        for index in [0, 1] {
            vm.emit("_", &[("", cell(b'@', 1, index))]);
        }
        assert_eq!(vm.run_version(version, false).0, "1\n1\n", "{version}");
    }
}

#[test]
fn scalar_timer_alias_shares_the_first_counter() {
    for version in [481, 555] {
        let mut vm = Fixture::default();
        let alias = || reference(b'@', 111);
        vm.emit("WAIT", &[("TIME", integer(17))]);
        vm.emit("_", &[("", alias())]);
        vm.emit("SYSTEM", &[("TIMECOUNT", integer(0))]);
        vm.emit("WAIT", &[("TIME", integer(6))]);
        vm.emit("_", &[("", alias())]);
        vm.emit("SYSTEM", &[("TIMECOUNT2", integer(0))]);
        vm.emit("WAIT", &[("TIME", integer(15))]);
        vm.emit(
            "SYSTEM",
            &[("TIMECOUNT", integer(1)), ("TIMECOUNT2", integer(1))],
        );
        vm.emit("WAIT", &[("TIME", integer(5))]);
        vm.emit("_", &[("", alias())]);
        vm.emit("_", &[("", cell(b'@', 1, 1))]);
        assert_eq!(
            vm.run_version(version, false).0,
            "17\n17\n7\n7\n",
            "{version}"
        );
    }
}

#[test]
fn task_position_obeys_query_priority_and_requires_a_string_destination() {
    let mut vm = Fixture::default();
    vm.emit(
        "TASKINFO",
        &[
            ("EXIST", integer(1)),
            ("SCRIPTPOS", integer(1)),
            ("LET", output()),
        ],
    );
    vm.emit("_", &[("", output())]);
    vm.emit("LET", &[("SET", output()), ("SET", integer(19))]);
    vm.emit("TASKINFO", &[("SCRIPTPOS", integer(1)), ("LET", output())]);
    vm.emit("_", &[("", output())]);
    assert_eq!(vm.run(false).0, "1\n19\n");
}

#[test]
fn saved_task_capture_keeps_the_next_pc_and_original_source_path() {
    let mut vm = Fixture::default();
    vm.emit(
        "STR",
        &[("SET", reference(b'$', 1001)), ("SET", string(""))],
    );
    vm.emit(
        "TASKINFO",
        &[("SCRIPTPOS", integer(1)), ("LET", reference(b'$', 1001))],
    );
    vm.emit("_", &[("", reference(b'$', 1001))]);
    let expected = [
        b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
        b"aa",
        b"aa",
        b"aa",
        b"aaaaaaaa",
        b"aaaaaaac",
        b"aaaaaaaosource/main.ks\n",
    ]
    .concat();
    assert_eq!(vm.run_version(555, false).0.as_bytes(), expected);
}

#[test]
fn saved_task_restores_nested_control_stacks_across_a_call() {
    // Hand-encoded native records: two IFs, one call (IF/LOOP depth 1),
    // two LOOPs at iteration 1/2, then TEXTLINE 42, PC 11 and source path.
    let saved = [
        b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
        b"ac",
        b"abaaaaaaacaaaaaaag",
        b"acaaaaaaakaaaaaaam",
        b"ab",
        b"ababaaaaaaaeaaaaaaab",
        b"ac",
        b"aaaaaaaaacaaaaaaahaaaaaaabaaaaaaac",
        b"abaaaaaaakaaaaaaanaaaaaaabaaaaaaac",
        b"aaaaaackaaaaaaalaaaaaaaosource/main.ks",
    ]
    .concat();
    let mut vm = Fixture::default();
    vm.labels.push(("inner", 9));
    vm.emit("TASK", &[("SCRIPTPOS", string_bytes(&saved))]); // 0
    vm.branch("LOOP", 7); // 1
    vm.branch("IF", 6); // 2
    vm.emit("GOSUB", &[("#", string("inner"))]); // 3
    vm.emit("_", &[("", string("caller"))]); // 4
    vm.emit("WAIT", &[]); // 5
    vm.emit("IFEND", &[]); // 6
    vm.emit("LOOPEND", &[]); // 7
    vm.emit("END", &[]); // 8
    vm.branch("LOOP", 13); // 9
    vm.branch("IF", 12); // 10
    vm.emit("_", &[("", string("inner"))]); // 11
    vm.emit("IFEND", &[]); // 12
    vm.emit("LOOPEND", &[]); // 13
    vm.emit("RETURN", &[]); // 14
    assert_eq!(
        vm.run(false).0,
        "inner\ninner\ncaller\ninner\ninner\ncaller\n"
    );
}

fn output() -> Vec<u8> {
    b"H\x03\0@\xe8\x03".to_vec()
}

fn cell(prefix: u8, slot: u16, index: i64) -> Vec<u8> {
    [
        vec![b'V', 3, 0, prefix],
        slot.to_le_bytes().to_vec(),
        integer(index),
        b")\x01\0\0".to_vec(),
    ]
    .concat()
}

fn array(prefix: u8, slot: u16) -> Vec<u8> {
    [vec![b'v', 3, 0, prefix], slot.to_le_bytes().to_vec()].concat()
}

fn reference(prefix: u8, slot: u16) -> Vec<u8> {
    [vec![b'H', 3, 0, prefix], slot.to_le_bytes().to_vec()].concat()
}

#[test]
fn type_four_string_expressions_use_the_floating_stack() {
    // `string` formats with sprintf("%f") on the floating stack and
    // with _i64toa on the integer stack, where 7.5 truncates first.
    let mut fraction = [b"F\x08\0".as_slice(), &7.5f64.to_le_bytes()].concat();
    fraction.extend(b"s\0\0");
    let mut two = integer(2);
    two.extend(b"s\0\0");
    let cases = [(&fraction, 4), (&two, 4), (&fraction, 3)];
    for version in [247, 290, 481, 500, 555] {
        let mut vm = Fixture::default();
        vm.emit(
            "STR",
            &[("SET", reference(b'$', 1001)), ("SET", string(""))],
        );
        for (value, value_type) in cases {
            vm.emit(
                "LET",
                &[("LET", reference(b'$', 1001)), ("SET", value.clone())],
            );
            vm.args.last_mut().unwrap().1 = value_type;
            vm.emit("_", &[("", reference(b'$', 1001))]);
        }
        let (output, _) = vm.execute_version(version, false);
        if matches!(version, 247 | 290) {
            // Their entry tables end at type 3.
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("expression argument type"), "{stderr}");
        } else {
            assert_eq!(success(output), "7.500000\n2.000000\n7\n", "{version}");
        }
    }
}

#[test]
fn headless_dialog_input_writes_both_results_and_accepts_the_default_text() {
    let mut vm = Fixture::default();
    vm.emit(
        "STR",
        &[("SET", reference(b'$', 1001)), ("SET", string("old"))],
    );
    vm.emit(
        "DIALOG",
        &[
            ("INPUT", integer(1)),
            ("DEFSTR", string("alpha beta")),
            ("INPUTLIMIT", integer(3)),
            ("LET", output()),
            ("LETSTR", reference(b'$', 1001)),
        ],
    );
    vm.emit("_", &[("", output())]);
    vm.emit("_", &[("", reference(b'$', 1001))]);
    assert_eq!(vm.run(false).0, "1\nalpha beta\n");
}

#[test]
fn task_text_queries_read_returncode_metadata_per_task() {
    // Erewhon 0x44d873 and 0x44d87b copy the descriptor's first two
    // DWORDs. NEXTVOICE is metadata, not a scan for following SOUND calls.
    let mut vm = Fixture::default();
    for (line, voice) in [(391, 29), (513, 0xffff_fffb)] {
        vm.return_code(line, voice);
        for field in ["TEXTLINE", "NEXTVOICE"] {
            vm.emit("TASKINFO", &[(field, integer(1)), ("LET", output())]);
            vm.emit("_", &[("", output())]);
        }
    }
    vm.emit(
        "TASKINFO",
        &[
            ("ID", string("missing")),
            ("TEXTLINE", integer(1)),
            ("LET", output()),
        ],
    );
    vm.emit("_", &[("", output())]);
    assert_eq!(vm.run(false).0, "391\n29\n513\n-5\n0\n");
}

#[test]
fn textline_reads_the_whole_descriptor_dword_with_signed_extension() {
    let mut vm = Fixture::default();
    vm.return_code(0x89ab_3579, 0x2468_abcd);
    vm.emit("TASKINFO", &[("TEXTLINE", integer(1)), ("LET", output())]);
    vm.emit("_", &[("", output())]);
    assert_eq!(vm.run(false).0, "-1985268359\n");
}

#[test]
fn strfirst_selects_the_first_bytewise_minimum_in_its_inclusive_range() {
    // Drapri 0x45592d..0x455a2e compares unsigned bytes up to NUL.
    // Equal strings keep the earlier index; a reversed range keeps NO.
    let mut vm = Fixture::default();
    vm.emit("STR", &[("SET", cell(b'$', 1001, 6)), ("SET", string(""))]);
    for (index, value) in ["z", "b", "aa", "aa", "q", "a"].into_iter().enumerate() {
        vm.emit(
            "LET",
            &[
                ("SET", cell(b'$', 1001, index as i64)),
                ("SET", string(value)),
            ],
        );
    }
    for (low, high) in [(1, 4), (3, 5), (4, 2), (0, 5)] {
        vm.emit(
            "VARINFO",
            &[
                ("STRFIRST", integer(1)),
                ("SET", array(b'$', 1001)),
                ("NO", integer(low)),
                ("NO2", integer(high)),
                ("LET", output()),
            ],
        );
        vm.emit("_", &[("", output())]);
    }
    assert_eq!(vm.run_version(555, false).0, "2\n5\n4\n5\n");
}

#[test]
fn strfirst_on_numeric_storage_leaves_the_destination_unchanged() {
    let mut vm = Fixture::default();
    vm.emit("LET", &[("SET", output()), ("SET", integer(19))]);
    vm.emit(
        "VARINFO",
        &[
            ("STRFIRST", integer(1)),
            ("SET", array(b'@', 1000)),
            ("NO", integer(0)),
            ("NO2", integer(0)),
            ("LET", output()),
        ],
    );
    vm.emit("_", &[("", output())]);
    assert_eq!(vm.run(false).0, "19\n");
}

#[test]
fn rnd_uses_the_native_32_bit_mt_stream_and_defaults_set2_to_zero() {
    // Seed 1: MT words begin 1791095845, 4282876139, 3093770124.
    // Native MATH uses one unsigned word, then a signed 64-bit remainder.
    let mut vm = Fixture::default();
    for fields in [
        vec![("SET", integer(0)), ("SET2", integer(0xffff_ffff))],
        vec![("SET", integer(-11)), ("SET2", integer(23))],
        vec![("SET", integer(7))],
    ] {
        let mut fields = fields;
        fields.extend([("RND", integer(1)), ("LET", output())]);
        vm.emit("MATH", &fields);
        vm.emit("_", &[("", output())]);
    }
    // 4282876139 % 35 = 24; 3093770124 % 8 = 4.
    assert_eq!(vm.run(false).0, "1791095845\n13\n4\n");
}

#[test]
fn rnd_consumes_equal_endpoints_and_sorts_a_signed_reversed_range() {
    let mut vm = Fixture::default();
    for (low, high) in [(17, 17), (0, 12), (23, -11)] {
        vm.emit(
            "MATH",
            &[
                ("SET", integer(low)),
                ("SET2", integer(high)),
                ("RND", integer(1)),
                ("LET", output()),
            ],
        );
        vm.emit("_", &[("", output())]);
    }
    // Seed 1's second word is 4282876139, whose remainder modulo 13 is 9.
    // Its third word is 3093770124: modulo 35 gives 4, then add -11.
    assert_eq!(vm.run(false).0, "17\n9\n-7\n");
}

#[test]
fn cginfo_color_reads_local_rgb_even_when_the_source_is_hidden_and_transparent() {
    // Erewhon 0x43d992 reads B,G,R at SET/SET2 without layer transforms,
    // clipping, visibility or alpha. The result is an ordinary 0xRRGGBB integer.
    let mut vm = Fixture::default();
    for name in ["source", "result"] {
        vm.emit(
            "CG",
            &[
                ("ID", string(name)),
                ("FILE", string("")),
                ("SX", integer(3)),
                ("SY", integer(5)),
            ],
        );
    }
    vm.emit(
        "CGACT",
        &[
            ("ID", string("source")),
            ("RECTPAINT3", integer(1)),
            ("SET", integer(0x00315fbd)),
        ],
    );
    vm.emit(
        "CG",
        &[
            ("ID", string("source")),
            ("E", integer(0)),
            ("X", integer(77)),
            ("Y", integer(-31)),
        ],
    );
    vm.emit(
        "CGINFO",
        &[
            ("ID", string("source")),
            ("COLOR", integer(1)),
            ("SET", integer(1)),
            ("SET2", integer(3)),
            ("LET", output()),
        ],
    );
    vm.emit(
        "CGACT",
        &[
            ("ID", string("result")),
            ("RECTPAINT", integer(1)),
            ("SET", output()),
        ],
    );
    // A render fixture needs a logical canvas even without YSCF.
    vm.emit("SYSTEM", &[("SX", integer(17)), ("SY", integer(11))]);
    let (_, pixels) = vm.run(true);
    assert_eq!(pixels.unwrap().get_pixel(1, 3).0, [0x31, 0x5f, 0xbd, 255]);
}

#[test]
fn system_textnum_reads_the_selected_script_index_record() {
    // Erewhon 0x451ef5 reads the text-count table loaded from YSTL at
    // 0x45f7dd. NO is a one-based table position, not a script ID.
    for version in [481u32, 555] {
        let mut code = Vec::new();
        let mut args = Vec::new();
        let mut data = Vec::new();
        let output = b"H\x03\0@\xe8\x03";
        for no in [None, Some(-1i64), Some(0), Some(1), Some(2), Some(3)] {
            let mut fields = vec![(1, b"B\x01\0\x01".to_vec()), (3, output.to_vec())];
            if let Some(no) = no {
                fields.push((2, [b"L\x08\0".as_slice(), &no.to_le_bytes()].concat()));
            }
            code.push([0, fields.len() as u8, 0, 0]);
            for (id, bytes) in fields {
                args.push((id, 1, bytes.len() as u32, data.len() as u32));
                data.extend(bytes);
            }
            code.push([1, 1, 0, 0]);
            args.push((0, 1, output.len() as u32, data.len() as u32));
            data.extend(output);
        }
        code.push([2, 0, 0, 0]);
        let mut script = script_with_arguments(&code, args.into_iter(), &data);
        script[4..8].copy_from_slice(&version.to_le_bytes());
        let mut members = bundle(
            version,
            3,
            b"SYSTEMINFO\0\x04SCRIPTNUM\0\0\0TEXTNUM\0\0\0NO\0\0\0LET\0\0\0_\0\x01\0\0\0END\0\0",
            &[("SYSTEM_START", 0)],
            &[1, 0, 1, 0, 0, 0, 0xe8, 3, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            script,
        );
        let mut index = file(b"YSTL");
        index[4..8].copy_from_slice(&version.to_le_bytes());
        index.extend(2u32.to_le_bytes());
        for (id, text_count) in [(7u32, 37u32), (11, 83)] {
            index.extend(id.to_le_bytes());
            index.extend(5u32.to_le_bytes());
            index.extend(b"scene");
            index.extend([0; 16]);
            index.extend(text_count.to_le_bytes());
        }
        members.push(("yst_list.ybn", index));
        let folder = Temp::new();
        fs::create_dir(folder.0.join("pac")).unwrap();
        write_archive(&folder.0.join("pac/bn.ypf"), &members);
        let actual = success(
            Command::new(env!("CARGO_BIN_EXE_yuris"))
                .arg("run")
                .arg(&folder.0)
                .output()
                .unwrap(),
        );
        assert_eq!(actual, "0\n0\n0\n37\n83\n0\n", "YSTB {version}");
    }
}

impl Fixture {
    fn run_task_route(mut self, version: u32) -> String {
        assert!(matches!(version, 247 | 290 | 500));
        self.emit("END", &[]);
        let mut table = Vec::new();
        for (name, args) in &self.commands {
            table.extend(name.as_bytes());
            table.extend([0, args.len() as u8]);
            for arg in args {
                table.extend(arg.as_bytes());
                table.extend([0, 0, 0]);
            }
        }
        let script = if matches!(version, 247 | 290) {
            // This fixture deliberately has no RETURNCODE: inline_script's
            // ordinary 12-byte argument records suffice for every instruction.
            let headers: Vec<_> = self.code.iter().map(|c| [c[0], c[1]]).collect();
            let (bytes, positions) = super::inline_script(version, &headers, self.args, &self.data);
            // 6-byte header + 12 bytes per argument, including END at 162.
            assert_eq!(positions, [0, 30, 60, 78, 96, 114, 144, 162]);
            bytes
        } else {
            let mut bytes = script_with_arguments(&self.code, self.args.into_iter(), &self.data);
            bytes[4..8].copy_from_slice(&version.to_le_bytes());
            bytes
        };
        let mut members = bundle(
            version,
            self.commands.len() as u32,
            &table,
            &[("SYSTEM_START", 0)],
            &[0, 0], // Zero declarations; STR below declares a frame local.
            script,
        );
        let mut index = file(b"YSTL");
        index[4..8].copy_from_slice(&version.to_le_bytes());
        index.extend(1u32.to_le_bytes());
        index.extend(1u32.to_le_bytes());
        index.extend(14u32.to_le_bytes());
        index.extend(b"source/main.ks");
        // These three profiles have no modern TEXTNUM DWORD.
        index.extend([0; 16]);
        members.push(("yst_list.ybn", index));
        let folder = Temp::new();
        fs::create_dir(folder.0.join("pac")).unwrap();
        write_archive(&folder.0.join("pac/bn.ypf"), &members);
        success(
            Command::new(env!("CARGO_BIN_EXE_yuris"))
                .arg("run")
                .arg(&folder.0)
                .output()
                .unwrap(),
        )
    }

    fn task_route_program(saved: &[u8]) -> Self {
        let mut vm = Self::default();
        vm.emit(
            "STR",
            &[("SET", reference(b'$', 1001)), ("SET", string(""))],
        ); // 0
        vm.emit(
            "TASKINFO",
            &[("SCRIPTPOS", integer(1)), ("LET", reference(b'$', 1001))],
        ); // 1: capture the next PC; source line 2 inline / 12 split.
        vm.emit("_", &[("", reference(b'$', 1001))]); // 2
        vm.emit("TASK", &[("SCRIPTPOS", string_bytes(saved))]); // 3
        vm.emit("_", &[("", string("must be skipped"))]); // 4
        vm.emit(
            "TASKINFO",
            &[("SCRIPTPOS", integer(1)), ("LET", reference(b'$', 1001))],
        ); // 5: target of the manual payload; retain frame storage.
        vm.emit("_", &[("", reference(b'$', 1001))]); // 6
        vm
    }
}

#[test]
fn task_route_247_saves_source_line_byte_pc_and_restores_the_file_number() {
    let saved = [
        b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
        b"aa",       // IF count 0
        b"ah",       // native +a4 = 7
        b"aa",       // call count 0
        b"aa",       // LOOP count 0
        b"ag",       // native +2c0 = 6
        b"bcdefghi", // saved source line 0x12345678
        b"aaaaaahc", // inline byte PC 114, instruction 5
        b"aaaaaaab", // native file number 1
    ]
    .concat();
    let first = [
        b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
        b"aa",
        b"aa",
        b"aa",
        b"aa",
        b"aa",
        b"aaaaaaac", // source line 2, not TEXTLINE 0
        b"aaaaaadm", // next inline byte PC 60, not instruction index 2
        b"aaaaaaab", // file 1; no path length or bytes
    ]
    .concat();
    let second = [
        b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
        b"aa",
        b"ah",
        b"aa",
        b"aa",
        b"ag",
        b"aaaaaaag", // source line is updated to 6 at the target instruction
        b"aaaaaaja", // next inline byte PC 144
        b"aaaaaaab",
    ]
    .concat();
    assert_eq!((saved.len(), first.len(), second.len()), (42, 42, 42));
    let expected = [first.as_slice(), b"\n", second.as_slice(), b"\n"].concat();
    assert_eq!(
        Fixture::task_route_program(&saved)
            .run_task_route(247)
            .as_bytes(),
        expected,
    );
}

#[test]
fn task_route_290_uses_source_line_byte_pc_and_case_insensitive_source_path() {
    let saved = [
        b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
        b"aa",
        b"ah",
        b"aa",
        b"aa",
        b"ag",
        b"bcdefghi", // source line, not TEXTLINE
        b"aaaaaahc", // byte PC 114, instruction 5
        b"aaaaaaao",
        b"SOURCE/main.ks", // length 14, ASCII-folded lookup
    ]
    .concat();
    let first = [
        b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
        b"aa",
        b"aa",
        b"aa",
        b"aa",
        b"aa",
        b"aaaaaaac",
        b"aaaaaadm", // source line 2; next byte PC 60
        b"aaaaaaao",
        b"source/main.ks",
    ]
    .concat();
    let second = [
        b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
        b"aa",
        b"ah",
        b"aa",
        b"aa",
        b"ag",
        b"aaaaaaag",
        b"aaaaaaja", // source line 6; next byte PC 144
        b"aaaaaaao",
        b"source/main.ks", // emit original source spelling
    ]
    .concat();
    assert_eq!((saved.len(), first.len(), second.len()), (56, 56, 56));
    let expected = [first.as_slice(), b"\n", second.as_slice(), b"\n"].concat();
    assert_eq!(
        Fixture::task_route_program(&saved)
            .run_task_route(290)
            .as_bytes(),
        expected,
    );
}

#[test]
fn task_route_500_uses_textline_instruction_index_and_both_array_state_bytes() {
    let saved = [
        b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
        b"aa",
        b"ah",
        b"aa",
        b"aa",
        b"ag",
        b"bcdefghi", // TEXTLINE = 0x12345678
        b"aaaaaaaf", // split instruction index 5, not byte offset 114
        b"aaaaaaao",
        b"SOURCE/main.ks",
    ]
    .concat();
    let first = [
        b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
        b"aa",
        b"aa",
        b"aa",
        b"aa",
        b"aa",
        b"aaaaaaaa", // fresh TEXTLINE 0; fetched source line is 12
        b"aaaaaaac", // next split instruction index 2
        b"aaaaaaao",
        b"source/main.ks",
    ]
    .concat();
    let second = [
        b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
        b"aa",
        b"ah",
        b"aa",
        b"aa",
        b"ag",
        b"bcdefghi", // restored TEXTLINE survives source-line updates
        b"aaaaaaag", // next split instruction index 6
        b"aaaaaaao",
        b"source/main.ks",
    ]
    .concat();
    assert_eq!((saved.len(), first.len(), second.len()), (56, 56, 56));
    let expected = [first.as_slice(), b"\n", second.as_slice(), b"\n"].concat();
    assert_eq!(
        Fixture::task_route_program(&saved)
            .run_task_route(500)
            .as_bytes(),
        expected,
    );
}

#[cfg(windows)]
fn capture_builtin_stream(producer: &'static str, body: &[u8], mode: i64) -> yuris_host::Pixels {
    let mut vm = Fixture {
        capture_frame: Some(3),
        ..Fixture::default()
    };
    vm.emit("SYSTEM", &[("SX", integer(83)), ("SY", integer(79))]);
    vm.emit(
        "CG",
        &[
            ("ID", string("letters")),
            ("FILE", string("")),
            ("SX", integer(83)),
            ("SY", integer(79)),
        ],
    );
    vm.emit(
        "CGACT",
        &[
            ("ID", string("letters")),
            ("RECTPAINT", integer(1)),
            ("SET", integer(0x133b5f)),
        ],
    );
    vm.emit(
        "FONT",
        &[
            ("NAME", string("MS Gothic")),
            ("SX", integer(17)),
            ("SY", integer(23)),
            ("COLOR", integer(0xe18b35)),
            ("ANTIALIASING", integer(0)),
            ("DRAWMODE", integer(1)),
        ],
    );
    vm.emit(
        "TEXT",
        &[
            ("ID", string("LETTERS")),
            ("OUTPUTMODE", integer(mode)),
            ("AUTOCLICK", integer(0)),
            ("AUTORETURN", integer(0)),
            ("AUTOPAGE", integer(0)),
            ("WAIT", integer(0)),
        ],
    );
    match producer {
        "WORD" => {
            vm.emit("WORD", &[("", body.to_vec())]);
            // WORD's type-0 resource is the raw body, not an expression.
            vm.args.last_mut().unwrap().1 = 0;
        }
        "_" => vm.emit("_", &[("", string_bytes(body))]),
        _ => unreachable!(),
    }
    vm.return_code(7, 0);
    // Frame 1 may present before the suspended producer's text is consumed.
    // Three separate yields also leave enough frames for the mode-0 control.
    for _ in 0..3 {
        vm.emit("WAIT", &[("FRAME", integer(1))]);
    }
    vm.run(true).1.unwrap()
}

#[cfg(windows)]
fn assert_builtin_stream_reaches_png(producer: &'static str, body: &[u8]) {
    let muted = capture_builtin_stream(producer, body, 0);
    let drawn = capture_builtin_stream(producer, body, 1);
    assert_eq!(muted.dimensions(), (83, 79));
    assert_eq!(drawn.dimensions(), (83, 79));
    assert!(muted.pixels().all(|p| p.0 == [0x13, 0x3b, 0x5f, 255]));
    let ink: Vec<_> = drawn
        .enumerate_pixels()
        .filter(|(_, _, p)| p.0 == [0xe1, 0x8b, 0x35, 255])
        .map(|(x, y, _)| (x, y))
        .collect();
    assert!(
        !ink.is_empty(),
        "{producer} did not reach the bound CG bitmap"
    );
    assert!(ink.iter().all(|&(x, y)| x < 17 && y < 23));
    assert_eq!(drawn.get_pixel(82, 78).0, [0x13, 0x3b, 0x5f, 255]);
    assert_ne!(drawn, muted);
}

#[cfg(windows)]
#[test]
fn word_raw_stream_is_visible_in_the_bound_native_window_png() {
    assert_builtin_stream_reaches_png("WORD", b"M");
}

#[cfg(windows)]
#[test]
fn modern_expression_stream_is_visible_in_the_bound_native_window_png() {
    assert_builtin_stream_reaches_png("_", b"W");
}

impl Fixture {
    fn label(&mut self, name: &'static str) {
        self.labels.push((name, self.code.len() as u32));
    }

    fn task(
        &mut self,
        id: &'static str,
        label: Option<&'static str>,
        saved: bool,
        fields: &[(&'static str, i64)],
    ) {
        let mut operands = vec![("ID", string(id))];
        operands.extend(label.map(|label| ("#", string(label))));
        if saved {
            operands.push(("SCRIPTPOS", reference(b'$', 1001)));
        }
        operands.extend(fields.iter().map(|&(name, value)| (name, integer(value))));
        self.emit("TASK", &operands);
    }

    fn save_position(&mut self, id: &'static str) {
        self.emit(
            "STR",
            &[("SET", reference(b'$', 1001)), ("SET", string(""))],
        );
        self.emit(
            "TASKINFO",
            &[
                ("ID", string(id)),
                ("SCRIPTPOS", integer(1)),
                ("LET", reference(b'$', 1001)),
            ],
        );
    }

    fn print_task(&mut self, id: &'static str, fields: &[&'static str]) {
        for &field in fields {
            let query = [("ID", string(id)), (field, integer(1)), ("LET", output())];
            self.emit("TASKINFO", &query);
            self.emit("_", &[("", output())]);
        }
    }

    /// Runs with a task "o" that ends the program at its first instruction.
    fn with_other(mut self, version: u32) -> String {
        self.emit("END", &[]);
        self.label("other");
        self.run_version(version, false).0
    }
}

fn declaration_fixture() -> Fixture {
    Fixture {
        // Runtime declarations fill slots not initialized by the variable table.
        variables: Some(vec![0, 0]),
        binary: std::env::var_os("YURIS_SAVE_TEST_BINARY").map(Into::into),
        ..Fixture::default()
    }
}

fn nested_declarations(command: &'static str, prefix: u8, values: [Vec<u8>; 3]) -> Fixture {
    let mut vm = declaration_fixture();
    let place = reference(prefix, 1000);
    let floating = |vm: &mut Fixture| {
        if command == "FLT" {
            vm.retype(2);
        }
    };
    vm.emit(
        command,
        &[("SET", place.clone()), ("SET", values[0].clone())],
    );
    floating(&mut vm);
    vm.emit("GOSUB", &[("#", string("middle"))]);
    vm.emit("_", &[("", place.clone())]);
    floating(&mut vm);
    vm.emit("END", &[]);
    vm.label("middle");
    vm.emit(
        command,
        &[("SET", place.clone()), ("SET", values[1].clone())],
    );
    floating(&mut vm);
    vm.emit("GOSUB", &[("#", string("inner"))]);
    vm.emit("_", &[("", place.clone())]);
    floating(&mut vm);
    vm.emit("RETURN", &[]);
    vm.label("inner");
    vm.emit(command, &[("SET", place), ("SET", values[2].clone())]);
    floating(&mut vm);
    vm.emit("RETURN", &[]);
    vm
}

#[test]
fn runtime_declaration_integers_survive_nested_returns() {
    for version in [481, 555] {
        let vm = nested_declarations("INT", b'@', [integer(17), integer(41), integer(73)]);
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "73\n73\n",
            "{version}"
        );
    }
}

#[test]
fn runtime_declaration_floats_survive_nested_returns() {
    let float = |value: f64| [b"F\x08\0".as_slice(), &value.to_le_bytes()].concat();
    for version in [481, 555] {
        let vm = nested_declarations("FLT", b'@', [float(17.5), float(41.75), float(73.125)]);
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "73.125\n73.125\n",
            "{version}"
        );
    }
}

#[test]
fn runtime_declaration_strings_survive_nested_returns() {
    for version in [481, 555] {
        let vm = nested_declarations(
            "STR",
            b'$',
            [string("main"), string("middle"), string("inner")],
        );
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "inner\ninner\n",
            "{version}"
        );
    }
}

#[test]
fn runtime_declaration_array_shapes_and_writes_survive_return() {
    for version in [481, 555] {
        let mut vm = declaration_fixture();
        vm.emit("INT", &[("SET", cell(b'@', 1000, 2)), ("SET", integer(17))]);
        vm.emit("GOSUB", &[("#", string("inner"))]);
        vm.emit("LET", &[("LET", cell(b'@', 1000, 2)), ("SET", integer(84))]);
        vm.emit("_", &[("", cell(b'@', 1000, 0))]);
        vm.emit("_", &[("", cell(b'@', 1000, 2))]);
        vm.emit("END", &[]);
        vm.label("inner");
        vm.emit("INT", &[("SET", cell(b'@', 1000, 3)), ("SET", integer(73))]);
        vm.emit("RETURN", &[]);
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "73\n84\n",
            "{version}"
        );
    }
}

#[test]
fn runtime_declarations_are_shared_with_another_task() {
    for version in [481, 555] {
        let mut vm = declaration_fixture();
        vm.emit(
            "INT",
            &[("SET", reference(b'@', 1000)), ("SET", integer(17))],
        );
        vm.task("worker", Some("worker"), false, &[("Z", 10)]);
        vm.emit("WAIT", &[("TIME", integer(16))]);
        vm.emit("_", &[("", reference(b'@', 1000))]);
        vm.emit("END", &[]);
        vm.label("worker");
        vm.emit(
            "INT",
            &[("SET", reference(b'@', 1000)), ("SET", integer(73))],
        );
        vm.emit("TASKEND", &[("ID", string("worker"))]);
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "73\n",
            "{version}"
        );
    }
}

fn variable_rows(rows: &[(u8, u16, i64)]) -> Vec<u8> {
    let mut bytes = (rows.len() as u16).to_le_bytes().to_vec();
    for &(scope, script, value) in rows {
        bytes.extend([scope, 0]);
        bytes.extend(script.to_le_bytes());
        bytes.extend(1000u16.to_le_bytes());
        bytes.extend([1, 0]);
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

#[test]
fn startup_variable_rows_apply_in_file_order_before_script_statics() {
    for version in [481, 555] {
        for (rows, expected) in [
            (&[(1, 0, 17), (2, 1, 73), (3, 2, 41)][..], "73\n"),
            (&[(1, 0, 17), (3, 2, 41)][..], "41\n"),
            (&[(3, 2, 41), (1, 0, 17)][..], "17\n"),
            (&[(2, 1, 41), (1, 0, 17), (2, 1, 73)][..], "73\n"),
        ] {
            let mut vm = declaration_fixture();
            vm.variables = Some(variable_rows(rows));
            vm.emit("_", &[("", reference(b'@', 1000))]);
            assert_eq!(
                success(vm.execute_version(version, false).0),
                expected,
                "{version}"
            );
        }
    }
}

#[test]
fn startup_folder_variables_use_the_activated_global_slot() {
    for version in [481, 555] {
        let mut vm = declaration_fixture();
        vm.variables = Some(variable_rows(&[(3, 2, 41)]));
        vm.emit("_", &[("", reference(b'@', 1000))]);
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "41\n",
            "{version}"
        );
    }
}

#[test]
fn let_evaluates_float_variable_values_on_the_floating_stack_in_481_and_555() {
    // Both values have type 1. 481 and 555 still evaluate them on the
    // floating stack for an ordinary float variable, from slot 1000 and
    // including for +=. Declarations keep the value's type.
    let mut quotient = integer(5);
    quotient.extend(integer(2));
    quotient.extend(b"/\0\0");
    let half = [b"F\x08\0".as_slice(), &0.5f64.to_le_bytes()].concat();
    for version in [247, 290, 481, 500, 555] {
        let mut vm = declaration_fixture();
        vm.emit(
            "FLT",
            &[("SET", reference(b'@', 1000)), ("SET", integer(0))],
        );
        vm.retype(2);
        vm.emit(
            "INT",
            &[("SET", reference(b'@', 1001)), ("SET", integer(0))],
        );
        let print_float = |vm: &mut Fixture| {
            vm.emit("_", &[("", reference(b'@', 1000))]);
            vm.retype(2);
        };
        for slot in [1000, 1001] {
            vm.emit(
                "LET",
                &[("LET", reference(b'@', slot)), ("SET", quotient.clone())],
            );
        }
        print_float(&mut vm);
        vm.emit("_", &[("", reference(b'@', 1001))]);
        // The inline 247 and 290 fixtures cannot encode an operator.
        if !matches!(version, 247 | 290) {
            vm.emit(
                "LET",
                &[("LET", reference(b'@', 1000)), ("SET", half.clone())],
            );
            vm.assignments.push((vm.args.len() - 2, 1));
            print_float(&mut vm);
        }
        vm.emit(
            "FLT",
            &[("SET", reference(b'@', 1000)), ("SET", quotient.clone())],
        );
        print_float(&mut vm);
        let expected = match version {
            481 | 555 => "2.5\n2\n3\n2\n",
            500 => "2\n2\n2\n2\n",
            _ => "2\n2\n2\n",
        };
        assert_eq!(vm.run_version(version, false).0, expected, "{version}");
    }
}

#[test]
fn let_takes_the_floating_stack_from_the_declared_type_not_the_prefix() {
    // The LET handler checks the variable record's type byte. A `#`
    // destination reads the float variable as text, but its record is
    // still FLT (derived from Erewhon 0x44635b, not run).
    let mut quotient = integer(5);
    quotient.extend(integer(2));
    quotient.extend(b"/\0\0");
    for version in [481, 555] {
        let mut vm = declaration_fixture();
        vm.emit(
            "FLT",
            &[("SET", reference(b'@', 1000)), ("SET", integer(0))],
        );
        vm.retype(2);
        vm.emit(
            "LET",
            &[("LET", reference(b'#', 1000)), ("SET", quotient.clone())],
        );
        vm.emit("_", &[("", reference(b'@', 1000))]);
        vm.retype(2);
        // A whole float array keeps the value's type.
        vm.emit("FLT", &[("SET", cell(b'@', 1001, 2)), ("SET", integer(0))]);
        vm.retype(2);
        vm.emit(
            "LET",
            &[("LET", array(b'@', 1001)), ("SET", quotient.clone())],
        );
        vm.emit("_", &[("", cell(b'@', 1001, 1))]);
        vm.retype(2);
        assert_eq!(vm.run_version(version, false).0, "2.5\n2\n", "{version}");
    }
}

#[test]
fn let_keeps_the_value_stack_for_a_float_system_slot() {
    // The handler takes the floating stack only for slots from 1000 up
    // (Erewhon 0x44635b). Slot 900 is declared FLT in the variable table.
    let mut row = vec![1, 0, 1, 0, 0, 0];
    row.extend(900u16.to_le_bytes());
    row.extend([2, 0]);
    row.extend(0f64.to_le_bytes());
    let mut quotient = integer(5);
    quotient.extend(integer(2));
    quotient.extend(b"/\0\0");
    for version in [481, 555] {
        let mut vm = declaration_fixture();
        vm.variables = Some(row.clone());
        vm.emit(
            "LET",
            &[("LET", reference(b'@', 900)), ("SET", quotient.clone())],
        );
        vm.emit("_", &[("", reference(b'@', 900))]);
        vm.retype(2);
        assert_eq!(vm.run_version(version, false).0, "2\n", "{version}");
    }
}

#[test]
fn let_keeps_the_text_path_for_a_string_task_argument() {
    // Unverified in the original: a type-3 task argument assigned to a
    // float variable in 481 and 555 keeps its text, as before the
    // floating LET rule.
    for version in [481, 555] {
        let mut vm = declaration_fixture();
        vm.emit(
            "TASK",
            &[
                ("#", string("target")),
                ("TINT", integer(7341)),
                ("TSTR", string("12.5")),
                (
                    "TFLT",
                    [b"F\x08\0".as_slice(), &19.375f64.to_le_bytes()].concat(),
                ),
            ],
        );
        vm.args.last_mut().unwrap().1 = 2;
        vm.label("target");
        vm.emit(
            "FLT",
            &[("SET", reference(b'@', 1000)), ("SET", integer(0))],
        );
        vm.retype(2);
        vm.emit(
            "LET",
            &[("LET", reference(b'@', 1000)), ("SET", cell(b'$', 69, 1))],
        );
        vm.args.last_mut().unwrap().1 = 3;
        vm.emit("_", &[("", reference(b'@', 1000))]);
        vm.retype(2);
        assert_eq!(vm.run_version(version, false).0, "12.5\n", "{version}");
    }
}

#[test]
fn runtime_declaration_replaces_the_type_and_shape_of_an_activated_slot() {
    for version in [481, 555] {
        let mut vm = declaration_fixture();
        vm.variables = Some(variable_rows(&[(1, 0, 17)]));
        vm.emit("GOSUB", &[("#", string("inner"))]);
        vm.emit(
            "LET",
            &[("LET", cell(b'$', 1000, 2)), ("SET", string("tail"))],
        );
        vm.emit("_", &[("", cell(b'$', 1000, 0))]);
        vm.emit("_", &[("", cell(b'$', 1000, 2))]);
        vm.emit("END", &[]);
        vm.label("inner");
        vm.emit(
            "STR",
            &[("SET", cell(b'$', 1000, 3)), ("SET", string("inner"))],
        );
        vm.emit("RETURN", &[]);
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "inner\ntail\n",
            "{version}"
        );
    }
}

#[test]
fn group_initialization_resets_activated_variables() {
    for version in [481, 555] {
        for (class, flag) in [(1, "G_INT"), (2, "G_INT2"), (3, "G_INT3"), (4, "G_INT4")] {
            let mut vm = declaration_fixture();
            let mut rows = variable_rows(&[(1, 0, 17)]);
            rows[3] = class;
            vm.variables = Some(rows);
            vm.emit(
                "LET",
                &[("LET", reference(b'@', 1000)), ("SET", integer(41))],
            );
            vm.emit("VARACT", &[("INIT", integer(0)), (flag, integer(0))]);
            vm.emit("_", &[("", reference(b'@', 1000))]);
            assert_eq!(
                success(vm.execute_version(version, false).0),
                "17\n",
                "{version} {flag}"
            );
        }
    }
}

#[test]
fn group_initialization_restores_the_declared_type_and_shape() {
    for version in [481, 555] {
        let mut vm = declaration_fixture();
        let mut rows = variable_rows(&[(1, 0, 17)]);
        rows[3] = 1;
        vm.variables = Some(rows);
        vm.emit(
            "STR",
            &[("SET", cell(b'$', 1000, 3)), ("SET", string("changed"))],
        );
        vm.emit("VARACT", &[("INIT", integer(1)), ("G_INT", integer(1))]);
        vm.emit("_", &[("", reference(b'@', 1000))]);
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "17\n",
            "{version}"
        );
    }
}

#[test]
fn group_initialization_without_masks_resets_default_class_globals() {
    for version in [481, 555] {
        for (class, expected) in [(0, "17\n"), (1, "41\n"), (4, "41\n")] {
            let mut vm = declaration_fixture();
            let mut rows = variable_rows(&[(1, 0, 17)]);
            rows[3] = class;
            vm.variables = Some(rows);
            vm.emit(
                "LET",
                &[("LET", reference(b'@', 1000)), ("SET", integer(41))],
            );
            vm.emit("VARACT", &[("INIT", integer(0))]);
            vm.emit("_", &[("", reference(b'@', 1000))]);
            assert_eq!(
                success(vm.execute_version(version, false).0),
                expected,
                "{version} {class}"
            );
        }
    }
}

#[test]
fn group_initialization_without_masks_restores_an_untyped_global_row() {
    for version in [481, 555] {
        let mut vm = declaration_fixture();
        vm.variables = Some(vec![1, 0, 1, 1, 0, 0, 0xe8, 3, 0, 0]);
        vm.emit(
            "INT",
            &[("SET", reference(b'@', 1000)), ("SET", integer(37))],
        );
        vm.emit("VARACT", &[("INIT", integer(0))]);
        vm.emit("_", &[("", reference(b'@', 1000))]);
        let output = vm.execute_version(version, false).0;
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("untyped variable initializer"));
    }
}

fn cached_script_fixture(version: u32, disabled_task: bool, capture_group: bool) -> String {
    let statements = |items: Vec<(u8, Vec<Vec<u8>>)>| {
        let mut code = Vec::new();
        let mut args = Vec::new();
        let mut data = Vec::new();
        for (opcode, fields) in items {
            code.push([opcode, fields.len() as u8, 0, 0]);
            for (field, bytes) in fields.into_iter().enumerate() {
                let kind = if bytes.first() == Some(&b'M') { 3 } else { 1 };
                args.push((field as u16, kind, bytes.len() as u32, data.len() as u32));
                data.extend(bytes);
            }
        }
        let mut script = script_with_arguments(&code, args.into_iter(), &data);
        script[4..8].copy_from_slice(&version.to_le_bytes());
        script
    };
    let place = reference(b'@', 1000);
    let mut main = vec![(0, vec![place.clone()])];
    if disabled_task {
        main.push((5, vec![string("worker"), string("two"), integer(0)]));
        main.push((0, vec![place.clone()]));
    } else {
        for label in ["two", "three", "two"] {
            main.push((1, vec![string(label)]));
            main.push((0, vec![place.clone()]));
        }
    }
    if capture_group {
        main.push((6, vec![integer(1), integer(0), integer(0)]));
        main.push((2, vec![reference(b'@', 1004), integer(97)]));
        main.push((7, vec![integer(0), integer(1)]));
        main.push((0, vec![reference(b'@', 1004)]));
    }
    main.push((3, vec![]));
    let table = b"_\0\x01\0\0\0GOSUB\0\x01#\0\0\0LET\0\x02LET\0\0\0SET\0\0\0END\0\0RETURN\0\0TASK\0\x03ID\0\0\0#\0\0\0E\0\0\0SAVE\0\x03DNO\0\0\0G_INT\0\0\0MEM\0\0\0LOAD\0\x02MEM\0\0\0DNO\0\0\0";
    let mut variables = variable_rows(&[(1, 0, 17), (2, 2, 41), (2, 3, 73)]);
    if capture_group {
        variables[..2].copy_from_slice(&4u16.to_le_bytes());
        for offset in [3, 19, 35] {
            variables[offset] = 1;
        }
        variables.extend([2, 1]);
        variables.extend(2u16.to_le_bytes());
        variables.extend(1004u16.to_le_bytes());
        variables.extend([1, 0]);
        variables.extend(84i64.to_le_bytes());
    }
    let mut members = bundle(
        version,
        8,
        table,
        &[("SYSTEM_START", 0)],
        &variables,
        statements(main),
    );
    let labels = &mut members
        .iter_mut()
        .find(|item| item.0 == "ysl.ybn")
        .unwrap()
        .1;
    labels[8..12].copy_from_slice(&3u32.to_le_bytes());
    for (name, id) in [(b"two".as_slice(), 2u16), (b"three", 3)] {
        labels.push(name.len() as u8);
        labels.extend(name);
        labels.extend([0; 8]);
        labels.extend(id.to_le_bytes());
        labels.extend([0; 2]);
    }
    for (name, value) in [("yst00002.ybn", 47), ("yst00003.ybn", 79)] {
        members.push((
            name,
            statements(vec![
                (0, vec![place.clone()]),
                (2, vec![place.clone(), integer(value)]),
                (4, vec![]),
            ]),
        ));
    }
    let folder = Temp::new();
    fs::create_dir(folder.0.join("pac")).unwrap();
    write_archive(&folder.0.join("pac/bn.ypf"), &members);
    let mut command = Command::new(
        std::env::var_os("YURIS_SAVE_TEST_BINARY")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_yuris").into()),
    );
    command
        .arg("run")
        .arg(&folder.0)
        .env_remove("YURIS_SAVE_DIR");
    if capture_group {
        command.env("YURIS_SAVE_DIR", folder.0.join("save"));
    }
    success(command.output().unwrap())
}

#[test]
fn cached_scripts_keep_the_latest_global_slot_instead_of_restoring_statics() {
    for version in [481, 555] {
        assert_eq!(
            cached_script_fixture(version, false, false),
            "17\n41\n47\n73\n79\n79\n47\n",
            "{version}"
        );
    }
}

#[test]
fn a_disabled_task_still_initializes_its_uncached_script_statics() {
    for version in [481, 555] {
        assert_eq!(
            cached_script_fixture(version, true, false),
            "17\n41\n",
            "{version}"
        );
    }
}

#[test]
fn group_saves_include_statics_of_an_earlier_cached_script() {
    for version in [481, 555] {
        assert_eq!(
            cached_script_fixture(version, false, true),
            "17\n41\n47\n73\n79\n79\n47\n84\n",
            "{version}"
        );
    }
}

#[test]
fn restoring_a_task_keeps_the_settings_the_command_leaves_out() {
    for version in [247, 290, 500, 481, 555] {
        for (fields, expected) in [
            (&[][..], "0\n0\n7\n"),
            (&[("E", 1)], "1\n0\n7\n"),
            (&[("A", 1), ("Z", 9)], "0\n1\n9\n"),
            (&[("E", 256), ("A", 257)], "0\n1\n7\n"),
        ] {
            let mut vm = Fixture::default();
            vm.task("o", Some("other"), false, &[("E", 0), ("A", 0), ("Z", 7)]);
            vm.save_position("o");
            vm.task("o", None, true, fields);
            vm.print_task("o", &["E", "A", "Z"]);
            assert_eq!(vm.with_other(version), expected, "{version}");
        }
    }
}

#[test]
fn a_task_that_restores_itself_yields_when_the_command_pauses_it() {
    for version in [247, 290, 500, 481, 555] {
        for (pause, expected) in [("E", "0\n1\n4\n"), ("A", "1\n0\n4\n")] {
            let mut vm = Fixture::default();
            vm.task("o", Some("other"), false, &[("Z", 5)]);
            vm.save_position("SYSTEM");
            vm.emit("_", &[("", string("once"))]);
            vm.task("SYSTEM", None, true, &[(pause, 0), ("Z", 4)]);
            vm.emit("END", &[]);
            vm.label("other");
            vm.print_task("SYSTEM", &["E", "A", "Z"]);
            let text = vm.run_version(version, false).0;
            assert_eq!(text, format!("once\n{expected}"), "{version} {pause}");
        }
    }
}

#[test]
fn a_label_in_an_existing_task_keeps_its_settings_and_calls() {
    for version in [481, 500, 555] {
        let mut vm = Fixture::default();
        vm.task("o", Some("other"), false, &[("A", 0), ("Z", 7)]);
        vm.task("o", Some("other"), false, &[]);
        vm.print_task("o", &["E", "A", "Z"]);
        vm.task("o", Some("other"), false, &[("E", 0), ("A", 1), ("Z", 9)]);
        vm.print_task("o", &["E", "A", "Z"]);
        vm.emit("GOSUB", &[("#", string("call"))]);
        vm.emit("_", &[("", string("returned"))]);
        vm.emit("END", &[]);
        vm.label("call");
        vm.emit("TASK", &[("#", string("jumped"))]);
        vm.emit("_", &[("", string("skipped"))]);
        vm.label("jumped");
        vm.emit("RETURN", &[]);
        let expected = "1\n0\n7\n0\n1\n9\nreturned\n";
        assert_eq!(vm.with_other(version), expected, "{version}");
    }
}

#[test]
fn task_operators_change_the_priority() {
    for version in [481, 500, 555] {
        for (assignment, value, expected) in [
            (0, -3, -3),
            (1, -9, -2),
            (2, 5, 2),
            (2, 7, 1),
            (3, 3, 21),
            (3, 0, 1),
            (4, 2, 3),
            (4, 9, 1),
            (4, 0, 7),
            (5, 9, 7),
        ] {
            let mut vm = Fixture::default();
            vm.task("o", Some("other"), false, &[("A", 0), ("Z", 7)]);
            vm.task("o", None, false, &[("Z", value)]);
            vm.assignments.push((vm.args.len() - 1, assignment));
            vm.print_task("o", &["Z"]);
            let text = vm.with_other(version);
            assert_eq!(text, format!("{expected}\n"), "{version} {assignment}");
        }
    }
}

#[test]
fn restart_changes_the_priority_except_in_555() {
    for version in [247, 290, 500, 481, 555] {
        let expected = if version == 555 { "7\n" } else { "9\n" };
        let mut vm = Fixture::default();
        vm.task("o", Some("other"), false, &[("A", 0), ("Z", 7)]);
        vm.task("o", None, false, &[("Z", 9), ("RESTART", 1)]);
        vm.print_task("o", &["Z"]);
        assert_eq!(vm.with_other(version), expected, "{version}");
    }
}

#[test]
fn configuring_a_missing_task_is_an_error() {
    for version in [247, 290, 500, 481, 555] {
        let mut vm = Fixture::default();
        vm.task("missing", None, false, &[("E", 1)]);
        let (output, _) = vm.execute_version(version, false);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("task does not exist"), "{version} {stderr}");
    }
}

#[test]
fn typed_call_arguments_and_results_convert_floats_with_fistp() {
    let inputs = [
        7.5,
        f64::from_bits(0x43df_ffff_ffff_ffff),
        2f64.powi(63),
        f64::INFINITY,
        f64::NAN,
    ];
    let floating = |value: f64| [b"F\x08\0".as_slice(), &value.to_le_bytes()].concat();
    for (version, parameters, returns) in [
        (247, 34, 38),
        (290, 34, 38),
        (481, 53, 60),
        (500, 34, 38),
        (555, 53, 60),
    ] {
        let mut vm = Fixture::default();
        let mut arguments = vec![("#", string("call"))];
        arguments.extend(
            ["PINT", "PINT2", "PINT3", "PINT4", "PINT5"]
                .into_iter()
                .zip(inputs)
                .map(|(name, value)| (name, floating(value))),
        );
        let first = vm.args.len();
        vm.emit("GOSUB", &arguments);
        for arg in &mut vm.args[first + 1..] {
            arg.1 = 2;
        }
        for index in 1..=inputs.len() as i64 {
            vm.emit("_", &[("", cell(b'@', returns, index))]);
        }
        vm.emit("END", &[]);
        vm.label("call");
        for index in 1..=inputs.len() as i64 {
            vm.emit("_", &[("", cell(b'@', parameters, index))]);
        }
        let results: Vec<_> = ["RINT", "RINT2", "RINT3", "RINT4", "RINT5"]
            .into_iter()
            .zip(inputs)
            .map(|(name, value)| (name, floating(value)))
            .collect();
        let first = vm.args.len();
        vm.emit("RETURN", &results);
        for arg in &mut vm.args[first..] {
            arg.1 = 2;
        }
        // Every integer-result entry uses FISTP for both precision modes.
        let expected: String = [7, i64::MAX - 1023, i64::MIN, i64::MIN, i64::MIN]
            .into_iter()
            .map(|value| format!("{value}\n"))
            .collect();
        assert_eq!(
            vm.run_version(version, false).0,
            expected.repeat(2),
            "{version}"
        );
    }
}

#[test]
fn task_registers_change_only_with_a_label() {
    for (version, register) in [(481, 67), (500, 42), (555, 67)] {
        for (label, expected) in [(None, "5\n6\n"), (Some("other"), "0\n9\n")] {
            let mut vm = Fixture::default();
            let first = [("A", 0), ("TINT", 5), ("TINT2", 6)];
            vm.task("o", Some("other"), false, &first);
            vm.save_position("o");
            vm.task("o", label, true, &[("A", 1), ("TINT2", 9)]);
            vm.emit("WAIT", &[]);
            vm.emit("END", &[]);
            vm.label("other");
            for index in [1, 2] {
                vm.emit("_", &[("", cell(b'@', register, index))]);
            }
            let text = vm.run_version(version, false).0;
            assert_eq!(text, expected, "{version}");
        }
    }
}

#[test]
fn task_parameter_lanes_keep_their_owner_across_nested_calls() {
    // The pinned 481/555 getters use 67/68/69. Slots 50/51/52 read handles.
    for (version, task, parameter) in [(481, 67, 53), (500, 42, 34), (555, 67, 53)] {
        let mut vm = Fixture::default();
        vm.emit(
            "TASK",
            &[
                ("#", string("target")),
                ("TINT", integer(73)),
                ("TFLT", integer(19)),
                ("TSTR", string("task")),
            ],
        );
        vm.label("target");
        for pass in 0..2 {
            for (prefix, slot) in [(b'@', task), (b'@', task + 1), (b'$', task + 2)] {
                vm.emit("_", &[("", cell(prefix, slot, 1))]);
            }
            if pass == 0 {
                vm.emit("GOSUB", &[("#", string("sub")), ("PINT", integer(991))]);
            }
        }
        vm.emit("END", &[]);
        vm.label("sub");
        for (prefix, slot) in [(b'@', task), (b'@', task + 1), (b'$', task + 2)] {
            vm.emit("_", &[("", cell(prefix, slot, 1))]);
        }
        vm.emit("_", &[("", cell(b'@', parameter, 1))]);
        vm.emit("RETURN", &[]);
        assert_eq!(
            vm.run_version(version, false).0,
            "73\n19\ntask\n73\n19\ntask\n991\n73\n19\ntask\n",
            "{version}"
        );
    }
}

#[test]
fn a_label_for_an_existing_task_is_an_error_in_the_older_engines() {
    for version in [247, 290] {
        for id in ["o", "SYSTEM"] {
            let mut vm = Fixture::default();
            vm.task("o", Some("other"), false, &[("E", 0)]);
            vm.task(id, Some("other"), false, &[]);
            vm.emit("END", &[]);
            vm.label("other");
            let (output, _) = vm.execute_version(version, false);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("task already exists"), "{version} {stderr}");
        }
    }
}

#[test]
fn a_text_wait_ends_before_a_later_timer_of_another_task() {
    for wait in ["RETURNCODE", "WAIT"] {
        let mut vm = Fixture::default();
        vm.task("o", Some("other"), false, &[]);
        vm.emit("WAIT", &[("FRAME", integer(3))]);
        vm.emit("_", &[("", cell(b'@', 1, 1))]);
        if wait == "WAIT" {
            vm.emit("WAIT", &[("FRAME", integer(1))]);
        } else {
            vm.return_code(7, 8);
        }
        vm.emit("_", &[("", cell(b'@', 1, 1))]);
        vm.emit("END", &[]);
        vm.label("other");
        vm.emit("WAIT", &[("TIME", integer(5000))]);
        vm.emit("_", &[("", string("other ran"))]);
        assert_eq!(vm.run(false).0, "750\n1000\n", "{wait}");
    }
}

#[test]
fn another_task_runs_first_when_its_timer_is_earlier_than_the_text_wait() {
    let mut vm = Fixture::default();
    vm.task("o", Some("other"), false, &[]);
    vm.emit("WAIT", &[("FRAME", integer(1))]);
    vm.return_code(7, 8);
    vm.emit("_", &[("", cell(b'@', 1, 1))]);
    vm.emit("END", &[]);
    vm.label("other");
    vm.emit("WAIT", &[("TIME", integer(499))]);
    vm.emit("_", &[("", cell(b'@', 1, 1))]);
    vm.emit("WAIT", &[("TIME", integer(5000))]);
    assert_eq!(vm.run(false).0, "499\n500\n");
}

#[test]
fn line_of_another_task_is_the_instruction_before_its_position() {
    for version in [247, 290, 500, 481, 555] {
        let mut vm = Fixture::default();
        vm.task("o", Some("other"), false, &[("E", 0)]);
        vm.print_task("o", &["LINE"]);
        vm.emit("END", &[]);
        vm.emit("END", &[]);
        vm.label("other");
        // 247 and 290 report the line the task last ran instead.
        let expected = match version {
            247 | 290 => "0\n",
            _ => "15\n",
        };
        assert_eq!(vm.run_version(version, false).0, expected, "{version}");
    }
}

#[test]
fn own_line_is_the_current_instruction() {
    for version in [247, 290, 500, 481, 555] {
        let mut vm = Fixture::default();
        vm.emit("_", &[("", string("x"))]);
        vm.emit("TASKINFO", &[("LINE", integer(1)), ("LET", output())]);
        vm.emit("_", &[("", output())]);
        let expected = match version {
            247 | 290 => "x\n2\n",
            _ => "x\n12\n",
        };
        assert_eq!(vm.run_version(version, false).0, expected, "{version}");
    }
}

#[test]
fn a_restored_line_is_the_restored_position() {
    for version in [500, 481, 555] {
        let mut vm = Fixture::default();
        vm.task("o", Some("other"), false, &[("E", 0)]);
        vm.save_position("o");
        vm.task("SYSTEM", None, true, &[("E", 1)]);
        vm.emit("_", &[("", string("skipped"))]);
        vm.emit("END", &[]);
        vm.label("other");
        vm.emit("WAIT", &[]);
        vm.emit("TASKINFO", &[("LINE", integer(1)), ("LET", output())]);
        vm.emit("_", &[("", output())]);
        assert_eq!(vm.run_version(version, false).0, "18\n", "{version}");
    }
}

#[test]
fn taskinfo_counts_nested_blocks_and_calls() {
    for version in [500, 481, 555] {
        let mut vm = Fixture::default();
        let fields = ["IFNEST", "GOSUBNEST", "LOOPNEST"];
        vm.print_task("SYSTEM", &fields);
        vm.branch("IF", 100);
        vm.branch("LOOP", 99);
        vm.branch("IF", 98);
        vm.emit("GOSUB", &[("#", string("call"))]);
        vm.emit("END", &[]);
        vm.label("call");
        vm.branch("LOOP", 97);
        vm.print_task("SYSTEM", &fields);
        vm.task("o", Some("other"), false, &[]);
        vm.emit("WAIT", &[]);
        vm.emit("END", &[]);
        vm.label("other");
        vm.print_task("SYSTEM", &fields);
        vm.print_task("o", &fields);
        while vm.code.len() < 101 {
            vm.emit("WAIT", &[]);
        }
        let expected = "0\n0\n0\n2\n1\n2\n2\n1\n2\n0\n0\n0\n";
        let text = vm.run_version(version, false).0;
        assert_eq!(text, expected, "{version}");
    }
}

#[test]
fn taskinfo_nesting_comes_after_textline_and_before_the_script_number() {
    for version in [500, 481, 555] {
        for (first, second, expected) in [
            ("NEXTVOICE", "IFNEST", "8\n"),
            ("IFNEST", "FILENO", "0\n"),
            ("GOSUBNEST", "IFNEST", "0\n"),
            ("LOOPNEST", "FILENO", "0\n"),
        ] {
            let mut vm = Fixture::default();
            vm.return_code(7, 8);
            let query = [(second, integer(1)), (first, integer(1)), ("LET", output())];
            vm.emit("TASKINFO", &query);
            vm.emit("_", &[("", output())]);
            let text = vm.run_version(version, false).0;
            assert_eq!(text, expected, "{version} {first}");
        }
    }
}

#[test]
fn taskinfo_about_a_missing_task_empties_the_destination() {
    for version in [247, 290, 500, 481, 555] {
        for field in ["EXIST", "Z", "FILE", "LINE", "SCRIPTPOS", "IFNEST"] {
            for text in [false, true] {
                let mut vm = Fixture::default();
                let target = reference(b'$', 1001);
                vm.emit("STR", &[("SET", target.clone()), ("SET", string("old"))]);
                vm.emit("LET", &[("SET", output()), ("SET", integer(19))]);
                let target = if text { target } else { output() };
                let query = [
                    ("ID", string("missing")),
                    (field, integer(1)),
                    ("LET", target.clone()),
                ];
                vm.emit("TASKINFO", &query);
                vm.emit("_", &[("", target)]);
                let expected = if text { "" } else { "0\n" };
                let result = vm.run_version(version, false).0;
                assert_eq!(result, expected, "{version} {field} {text}");
            }
        }
    }
}

#[test]
fn queries_without_a_handler_leave_the_destination_unchanged() {
    for version in [500, 481, 555] {
        for field in ["GOLABEL", "GOSUBLABEL", "TEXTPOS"] {
            let mut vm = Fixture::default();
            vm.emit("LET", &[("SET", output()), ("SET", integer(19))]);
            vm.print_task("SYSTEM", &[field]);
            let text = vm.run_version(version, false).0;
            assert_eq!(text, "19\n", "{version} {field}");
        }
    }
}

#[test]
fn a_task_number_is_part_of_the_name_in_the_older_engines() {
    for version in [247, 290] {
        let mut vm = Fixture::default();
        for (number, priority) in [(3, 7), (12, 8), (-4, 9)] {
            let start = [
                ("ID", string("o")),
                ("NO", integer(number)),
                ("#", string("other")),
                ("E", integer(0)),
                ("Z", integer(priority)),
            ];
            vm.emit("TASK", &start);
        }
        vm.emit("TASKEND", &[("ID", string("o")), ("NO", integer(12))]);
        for number in [3, 12, -4] {
            let query = [
                ("ID", string("o")),
                ("NO", integer(number)),
                ("Z", integer(1)),
                ("LET", output()),
            ];
            vm.emit("TASKINFO", &query);
            vm.emit("_", &[("", output())]);
        }
        vm.print_task("o.3", &["Z"]);
        vm.print_task("o", &["EXIST"]);
        assert_eq!(vm.with_other(version), "7\n0\n9\n7\n0\n", "{version}");
    }
}

#[test]
fn ending_a_missing_or_the_system_task_is_an_error() {
    for version in [247, 290, 500, 481, 555] {
        for (id, error) in [
            (Some("missing"), "task does not exist"),
            (Some("system"), "TASKEND of the system task"),
            (None, "TASKEND of the system task"),
        ] {
            let mut vm = Fixture::default();
            vm.emit("_", &[("", string("x"))]);
            let operands: Vec<_> = id.map(|id| ("ID", string(id))).into_iter().collect();
            vm.emit("TASKEND", &operands);
            let (output, _) = vm.execute_version(version, false);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(error), "{version} {stderr}");
        }
    }
}

#[test]
fn a_text_expression_holds_at_most_1024_bytes_in_every_version() {
    // 247 0x42aab3, 290 0x43b843, 500 disc 0x444995,
    // 481 0x4580ca, 555 0x455c46.
    for version in [247, 290, 500, 481, 555] {
        for (length, accepted) in [(1024, true), (1025, false)] {
            let text = "a".repeat(length);
            let mut vm = Fixture::default();
            vm.emit("_", &[("", string(&text))]);
            let (output, _) = vm.execute_version(version, false);
            assert_eq!(output.status.success(), accepted, "{version} {length}");
            if accepted {
                assert_eq!(success(output), text + "\n");
            } else {
                assert!(String::from_utf8_lossy(&output.stderr).contains("text expression length"));
            }
        }
    }
}

fn text_fixture(version: u32) -> Fixture {
    let mut vm = Fixture::default();
    if version == 247 {
        vm.packed.push(("yscfg.ybn", super::config_247()));
    } else if version == 290 {
        vm.packed.push(("yscfg.ybn", super::config_290()));
    }
    vm
}

#[test]
fn expression_output_reserves_one_more_byte_than_word_output() {
    for version in [247, 290, 500, 481, 555] {
        for (length, accepted) in [(8189, true), (8190, false)] {
            let mut vm = text_fixture(version);
            for _ in 0..7 {
                vm.emit("_", &[("", string(&"a".repeat(1024)))]);
            }
            vm.emit("_", &[("", string(&"b".repeat(length - 7 * 1024)))]);
            let (output, _) = vm.execute_version(version, true);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(
                output.status.success(),
                accepted,
                "{version} {length}: {stderr}"
            );
            if !accepted {
                assert!(stderr.contains("text expression buffer limit"), "{stderr}");
            }
        }
    }
}

#[test]
fn text_expression_limits_measure_the_prefix_before_the_first_nul() {
    for (version, characters) in [(247, 62), (290, 64), (500, 75), (481, 127), (555, 127)] {
        let mut bytes = b"a\0".to_vec();
        bytes.extend(vec![b'b'; 1024]);
        let mut vm = text_fixture(version);
        vm.emit("_", &[("", string_bytes(&bytes))]);
        assert_eq!(vm.run_version(version, false).0, "a\n", "{version}");

        for expression in [string_bytes(b"\0"), cell(b'$', characters, 0)] {
            let mut vm = text_fixture(version);
            vm.emit("WORD", &[("", vec![b'a'; 8189])]);
            vm.args.last_mut().unwrap().1 = 0;
            vm.emit("_", &[("", expression)]);
            let (output, _) = vm.execute_version(version, true);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{version}: {stderr}");
        }
    }
}

#[test]
fn text_expression_checks_buffer_space_before_the_source_limit() {
    for version in [247, 290, 500, 481, 555] {
        let mut vm = text_fixture(version);
        vm.emit("WORD", &[("", vec![b'a'; 7166])]);
        vm.args.last_mut().unwrap().1 = 0;
        vm.emit("_", &[("", string(&"b".repeat(1025)))]);
        let (output, _) = vm.execute_version(version, true);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{version}");
        assert!(
            stderr.contains("text expression buffer limit"),
            "{version}: {stderr}"
        );
    }
}

#[test]
fn a_247_lead_byte_at_the_text_buffer_boundary_does_not_error() {
    let mut vm = text_fixture(247);
    vm.emit("WORD", &[("", vec![b'a'; 8188])]);
    vm.args.last_mut().unwrap().1 = 0;
    vm.emit("_", &[("", string_bytes(b"\x82\0"))]);
    let (output, _) = vm.execute_version(247, true);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_position_of_another_task_holds_that_tasks_metadata() {
    for version in [500, 481, 555] {
        let mut vm = Fixture::default();
        vm.task("o", Some("other"), false, &[]);
        vm.return_code(1, 2);
        vm.emit("WAIT", &[]);
        vm.save_position("o");
        vm.task("SYSTEM", None, true, &[("E", 1)]);
        vm.emit("_", &[("", string("skipped"))]);
        vm.label("other");
        vm.return_code(7, 8);
        vm.emit("WAIT", &[("TIME", integer(2000))]);
        vm.print_task("SYSTEM", &["TEXTLINE", "NEXTVOICE"]);
        vm.emit("END", &[]);
        // NEXTVOICE is not part of a position.
        assert_eq!(vm.run_version(version, false).0, "7\n2\n", "{version}");
    }
}

#[test]
fn an_empty_position_changes_nothing() {
    for version in [247, 290, 500, 481, 555] {
        let mut vm = Fixture::default();
        vm.emit(
            "STR",
            &[("SET", reference(b'$', 1001)), ("SET", string(""))],
        );
        vm.task("o", Some("other"), false, &[("E", 0)]);
        vm.task("o", None, true, &[("E", 1)]);
        vm.emit("WAIT", &[]);
        vm.emit("END", &[]);
        vm.label("other");
        vm.emit("_", &[("", string("ran"))]);
        assert_eq!(vm.run_version(version, false).0, "ran\n", "{version}");
    }
}

#[test]
fn a_label_with_a_position_creates_the_task_there() {
    for version in [247, 290, 500, 481, 555] {
        let mut vm = Fixture::default();
        vm.task("o", Some("other"), false, &[("E", 0)]);
        vm.save_position("o");
        vm.task("new", Some("label"), true, &[("Z", 6)]);
        vm.print_task("new", &["E", "A", "Z"]);
        vm.emit("WAIT", &[]);
        vm.emit("END", &[]);
        vm.label("label");
        vm.emit("_", &[("", string("label"))]);
        vm.emit("END", &[]);
        vm.label("other");
        vm.emit("_", &[("", string("saved"))]);
        let text = vm.run_version(version, false).0;
        assert_eq!(text, "1\n1\n6\nsaved\n", "{version}");
    }
}

#[test]
fn a_label_keeps_the_text_metadata_of_the_task() {
    for version in [500, 481, 555] {
        for other in [false, true] {
            let mut vm = Fixture::default();
            let id = if other { "o" } else { "SYSTEM" };
            if other {
                vm.task("o", Some("text"), false, &[]);
                vm.emit("WAIT", &[("TIME", integer(2000))]);
                vm.task("o", Some("moved"), false, &[]);
                vm.emit("WAIT", &[("TIME", integer(9000))]);
                vm.emit("END", &[]);
            }
            vm.label("text");
            vm.return_code(7, 8);
            if other {
                vm.emit("WAIT", &[("TIME", integer(5000))]);
            }
            vm.task(id, Some("moved"), false, &[]);
            vm.emit("END", &[]);
            vm.label("moved");
            vm.print_task(id, &["TEXTLINE", "NEXTVOICE"]);
            let text = vm.run_version(version, false).0;
            assert_eq!(text, "7\n8\n", "{version} {other}");
        }
    }
}

#[test]
fn text_queries_need_a_string_destination() {
    for version in [500, 481, 555] {
        for (fields, expected) in [
            (&["FILE"][..], "19\n"),
            (&["FILE0"], "19\n"),
            (&["SCRIPTPOS"], "19\n"),
            // An integer destination keeps FILENO0.
            (&["FILENO0", "SCRIPTPOS"], "1\n"),
        ] {
            let mut vm = Fixture::default();
            vm.emit("LET", &[("SET", output()), ("SET", integer(19))]);
            let mut query: Vec<_> = fields.iter().map(|&f| (f, integer(1))).collect();
            query.push(("LET", output()));
            vm.emit("TASKINFO", &query);
            vm.emit("_", &[("", output())]);
            let text = vm.run_version(version, false).0;
            assert_eq!(text, expected, "{version} {fields:?}");
        }
    }
}

#[test]
fn rnd_over_the_whole_integer_range_returns_the_low_end() {
    // The whole range wraps the span to 0, and the engine crashes dividing
    // by it. The remainder is taken as 0, as for the spans 1 and -1 beside
    // it; the word is still consumed.
    let mut vm = Fixture::default();
    for (low, high) in [
        (i64::MIN, i64::MAX),
        (i64::MIN + 1, i64::MAX),
        (0, 0xffff_ffff),
    ] {
        vm.emit(
            "MATH",
            &[
                ("SET", integer(low)),
                ("SET2", integer(high)),
                ("RND", integer(1)),
                ("LET", output()),
            ],
        );
        vm.emit("_", &[("", output())]);
    }
    // Seed 1's third word is 3093770124.
    let expected = format!("{}\n{}\n3093770124\n", i64::MIN, i64::MIN + 1);
    assert_eq!(vm.run(false).0, expected);
}

/// Compares by configuring the task whose name the register holds.
fn assert_word_text(mut vm: Fixture, slot: u16, expected: &'static str) {
    vm.task(expected, Some("name"), false, &[("E", 0)]);
    vm.emit("TASK", &[("ID", reference(b'$', slot)), ("E", integer(0))]);
    vm.emit("WAIT", &[]);
    vm.emit("WAIT", &[("TIME", integer(5000))]);
    vm.label("name");
    let (output, _) = vm.execute_version(481, true);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
}

#[test]
fn a_drawn_text_expression_enters_the_word_buffer_normalized() {
    let mut vm = Fixture::default();
    vm.emit("_", &[("", string("a\tb"))]);
    assert_word_text(vm, 122, "a b");
}

#[test]
fn text_clear_needs_no_finished_line_outside_247() {
    let mut vm = Fixture::default();
    vm.emit("TEXT", &[("RETURN", integer(1))]);
    vm.emit("TEXT", &[("CLEAR", integer(1))]);
    vm.emit("TEXT", &[("PAGE", integer(1))]);
    assert_word_text(vm, 123, "P");
}

#[test]
fn text_clear_in_247_empties_only_a_line_finished_in_script_mode() {
    for (mode, expected) in [(0, ""), (1, "CRPE\n")] {
        let mut vm = Fixture::default();
        vm.emit("TEXT", &[("OUTPUTMODE", integer(mode))]);
        vm.task("o", Some("other"), false, &[]);
        vm.emit("RETURNCODE", &[]);
        vm.emit("END", &[]);
        vm.label("other");
        vm.emit("TEXT", &[("CLEAR", integer(1))]);
        vm.emit("_", &[("", reference(b'$', 58))]);
        vm.emit("END", &[]);
        assert_eq!(vm.run_version(247, false).0, expected, "{mode}");
    }
}

#[test]
fn text_return_comes_before_click_in_247() {
    let mut vm = Fixture::default();
    vm.emit(
        "TEXT",
        &[
            ("OUTPUTMODE", integer(1)),
            ("CLICK", integer(1)),
            ("RETURN", integer(1)),
        ],
    );
    vm.emit("_", &[("", reference(b'$', 58))]);
    assert_eq!(vm.run_version(247, false).0, "RC\n");
}

/// One built-in line whose window has no layer, then a second line.
fn unbound_text_window(bind: bool) -> Fixture {
    let mut vm = Fixture::default();
    vm.emit("TEXT", &[("OUTPUTMODE", integer(1))]);
    if bind {
        vm.task("o", Some("bind"), false, &[]);
    }
    vm.emit("WORD", &[("", b"a".to_vec())]);
    vm.args.last_mut().unwrap().1 = 0;
    vm.return_code(7, 0);
    vm.emit("WORD", &[("", b"b".to_vec())]);
    vm.args.last_mut().unwrap().1 = 0;
    vm.return_code(8, 0);
    vm.emit("END", &[]);
    vm.label("bind");
    vm.emit("WAIT", &[("TIME", integer(2000))]);
    let window = [
        ("ID", string("w")),
        ("FILE", string("")),
        ("SX", integer(8)),
        ("SY", integer(8)),
    ];
    vm.emit("CG", &window);
    vm.emit("TEXT", &[("ID", string("w"))]);
    vm.emit("WAIT", &[("TIME", integer(5000))]);
    vm
}

#[test]
fn a_replay_that_can_never_reach_its_line_stops_with_an_error() {
    for target in [None, Some(2)] {
        let mut vm = unbound_text_window(false);
        // A frame target is reached while the text waits.
        vm.capture_line = target;
        vm.capture_frame = Some(5);
        let (output, _) = vm.execute_version(481, true);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stuck = stderr.contains("text window has no layer to draw on");
        assert_eq!(stuck, target.is_some(), "{stderr}");
        assert_eq!(output.status.success(), target.is_none(), "{stderr}");
    }
}

#[cfg(windows)]
#[test]
fn another_task_can_still_bind_the_text_window() {
    let mut vm = unbound_text_window(true);
    vm.capture_line = Some(2);
    let (output, _) = vm.execute_version(481, true);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
}

#[test]
fn a_task_that_pauses_itself_does_not_run_on_when_no_other_task_is_left() {
    for version in [247, 290, 500, 481, 555] {
        for field in ["E", "A"] {
            let mut vm = Fixture::default();
            vm.emit("_", &[("", string("before"))]);
            vm.task("SYSTEM", None, false, &[(field, 0)]);
            vm.emit("_", &[("", string("after"))]);
            let text = vm.run_version(version, false).0;
            assert_eq!(text, "before\n", "{version} {field}");
        }
    }
}

#[test]
fn restart_without_a_label_lets_the_other_tasks_run_first() {
    for version in [247, 290, 500, 481, 555] {
        for (label, expected) in [(None, "other\nafter\n"), (Some("after"), "after\nother\n")] {
            if label.is_some() && matches!(version, 247 | 290) {
                continue;
            }
            let mut vm = Fixture::default();
            vm.task("o", Some("other"), false, &[("Z", 200)]);
            vm.task("SYSTEM", label, false, &[("RESTART", 1)]);
            vm.label("after");
            vm.emit("_", &[("", string("after"))]);
            vm.emit("WAIT", &[("TIME", integer(2000))]);
            vm.emit("END", &[]);
            vm.label("other");
            vm.emit("_", &[("", string("other"))]);
            vm.emit("WAIT", &[("TIME", integer(5000))]);
            let text = vm.run_version(version, false).0;
            assert_eq!(text, expected, "{version} {label:?}");
        }
    }
}

#[test]
fn restart_applies_an_operator_twice_except_in_555() {
    for (version, expected) in [(500, "13\n"), (481, "13\n"), (555, "7\n")] {
        let mut vm = Fixture::default();
        vm.task("o", Some("other"), false, &[("A", 0), ("Z", 7)]);
        let operands = [
            ("ID", string("o")),
            ("RESTART", integer(1)),
            ("Z", integer(3)),
        ];
        vm.emit("TASK", &operands);
        vm.assignments.push((vm.args.len() - 1, 1));
        vm.print_task("o", &["Z"]);
        assert_eq!(vm.with_other(version), expected, "{version}");
    }
}

fn run_fixture_program(mut fixture: Fixture, version: u32) -> Result<String, String> {
    use std::collections::HashMap;
    use yuris_core::vm::{Host, Limits, Program, Site};
    use yuris_core::ybn::{
        Command as VmCommand, CommandArgument, Commands, Label, Labels, Script, Variables,
    };
    fixture.emit("END", &[]);
    let commands = Commands {
        reserved: 0,
        commands: fixture
            .commands
            .iter()
            .map(|(name, args)| VmCommand {
                name: name.as_bytes(),
                arguments: args
                    .iter()
                    .map(|name| CommandArgument {
                        name: name.as_bytes(),
                        type_code: 0,
                        flags: 0,
                    })
                    .collect(),
            })
            .collect(),
        trailing: &[],
    };
    let mut bytes = if version < 300 {
        let code: Vec<_> = fixture.code.iter().map(|c| [c[0], c[1]]).collect();
        let (bytes, positions) = super::inline_script(version, &code, fixture.args, &fixture.data);
        for (_, index) in &mut fixture.labels {
            *index = positions[*index as usize];
        }
        bytes
    } else {
        script_with_arguments(&fixture.code, fixture.args.into_iter(), &fixture.data)
    };
    bytes[4..8].copy_from_slice(&version.to_le_bytes());
    let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(super::KEY)).unwrap())]);
    fixture.labels.insert(0, ("SYSTEM_START", 0));
    let labels = Labels {
        buckets: [0; 256],
        labels: fixture
            .labels
            .iter()
            .map(|(name, index)| Label {
                name: name.as_bytes(),
                checksum: 0,
                instruction: *index,
                script_id: 1,
                if_depth: 0,
                loop_depth: 0,
            })
            .collect(),
    };
    let variables = Variables { variables: vec![] };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    #[derive(Default)]
    struct Capture(Vec<u8>);
    impl Host for Capture {
        fn word(&mut self, _: Site, text: &[u8]) -> std::io::Result<()> {
            self.0.extend(text);
            self.0.push(b'\n');
            Ok(())
        }
    }
    let mut capture = Capture::default();
    program
        .run(&mut capture, Limits::default())
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8(capture.0).unwrap())
}

fn task_projection_fixture(expression: Vec<u8>, mode: u8) -> Fixture {
    task_projection_fixture_with_float(expression, mode, 19.375)
}

fn task_projection_fixture_with_float(expression: Vec<u8>, mode: u8, value: f64) -> Fixture {
    let mut vm = Fixture::default();
    vm.emit(
        "TASK",
        &[
            ("#", string("target")),
            ("TINT", integer(7341)),
            ("TSTR", string("task-lane")),
            (
                "TFLT",
                [b"F\x08\0".as_slice(), &value.to_le_bytes()].concat(),
            ),
        ],
    );
    vm.args.last_mut().unwrap().1 = 2;
    vm.label("target");
    vm.emit("_", &[("", expression)]);
    vm.args.last_mut().unwrap().1 = mode;
    vm
}

#[test]
fn task_special_reference_is_empty_in_program() {
    let fixture = task_projection_fixture(cell(b'#', 67, 1), 3);
    assert_eq!(run_fixture_program(fixture, 555), Ok(String::new()));
}

#[test]
fn task_special_reference_is_empty_in_cli() {
    let fixture = task_projection_fixture(cell(b'#', 67, 1), 3);
    assert_eq!(fixture.run_version(555, false).0, "");
}

#[test]
fn task_float_integer_consumer_in_program() {
    let fixture = task_projection_fixture(cell(b'@', 68, 1), 1);
    assert_eq!(run_fixture_program(fixture, 555), Ok("19\n".into()));
}

#[test]
fn task_float_integer_consumer_in_cli() {
    let fixture = task_projection_fixture(cell(b'@', 68, 1), 1);
    assert_eq!(fixture.run_version(555, false).0, "19\n");
}

#[test]
fn task_direct_read_consumer_modes_match_the_native_matrix() {
    // These are the twenty-three native selector/wrapper observations, not values
    // inferred from the task getter's return type or the prefix character.
    for slot in [67, 68, 69] {
        for prefix in *b"@$#" {
            for mode in [1, 2, 3] {
                if slot == 69 && prefix != b'#' && mode != 3 {
                    continue;
                }
                let expected = match (slot, prefix, mode) {
                    (69, b'@' | b'$', 3) => "task-lane\n",
                    (_, _, 3) => "",
                    (_, b'#', _) => "0\n",
                    (67, _, _) => "7341\n",
                    (68, _, 1) => "19\n",
                    (68, _, 2) => "19.375\n",
                    _ => unreachable!(),
                };
                for version in [481, 555] {
                    let program = run_fixture_program(
                        task_projection_fixture(cell(prefix, slot, 1), mode),
                        version,
                    );
                    assert_eq!(
                        program,
                        Ok(expected.into()),
                        "Program {version} {prefix} {slot} {mode}"
                    );
                    let cli = task_projection_fixture(cell(prefix, slot, 1), mode)
                        .run_version(version, false)
                        .0;
                    assert_eq!(cli, expected, "CLI {version} {prefix} {slot} {mode}");
                }
            }
        }
    }
}

#[test]
fn an_empty_task_projection_keeps_the_empty_text_output_policy() {
    for expression in [string(""), cell(b'#', 67, 1), cell(b'@', 68, 1)] {
        assert_eq!(
            run_fixture_program(task_projection_fixture(expression.clone(), 3), 555),
            Ok(String::new())
        );
        assert_eq!(
            task_projection_fixture(expression, 3)
                .run_version(555, false)
                .0,
            ""
        );
    }
}

#[test]
fn task_float_integer_consumers_follow_the_native_fistp_boundaries() {
    for (bits, expected) in [
        (0x7ff8000000000001, i64::MIN),
        (0x7ff0000000000000, i64::MIN),
        (0xfff0000000000000, i64::MIN),
        (0x43e0000000000000, i64::MIN),
        (0xc3e0000000000000, i64::MIN),
        (0x43e0000000000001, i64::MIN),
        (0xc3e0000000000001, i64::MIN),
        (0x43dfffffffffffff, i64::MAX - 1023),
        (0xc3dfffffffffffff, i64::MIN + 1024),
    ] {
        for prefix in *b"@$" {
            for version in [481, 555] {
                let fixture = || {
                    task_projection_fixture_with_float(cell(prefix, 68, 1), 1, f64::from_bits(bits))
                };
                let expected = format!("{expected}\n");
                assert_eq!(
                    run_fixture_program(fixture(), version),
                    Ok(expected.clone()),
                    "Program {version} {prefix} {bits:x}"
                );
                assert_eq!(
                    fixture().run_version(version, false).0,
                    expected,
                    "CLI {version} {prefix} {bits:x}"
                );
            }
        }
    }
}

#[test]
fn task_projection_keeps_the_unreviewed_domains_explicit() {
    let mut binary = cell(b'@', 68, 1);
    binary.extend(integer(1));
    binary.extend(b"+\0\0");
    let mut text_conversion = cell(b'@', 67, 1);
    text_conversion.extend(b"s\0\0");
    let mut number_conversion = cell(b'$', 69, 1);
    number_conversion.extend(b"i\0\0");
    let mut nested_index = vec![b'V', 3, 0, b'@', 67, 0];
    nested_index.extend(cell(b'@', 67, 1));
    nested_index.extend(b")\x01\0\0");
    for (expression, mode, expected) in [
        (binary, 1, "compound task parameter expression"),
        (text_conversion, 3, "compound task parameter expression"),
        (number_conversion, 1, "compound task parameter expression"),
        (nested_index, 1, "compound task parameter expression"),
        (cell(b'$', 69, 1), 1, "numeric task string expression"),
        (cell(b'@', 69, 1), 2, "numeric task string expression"),
    ] {
        for version in [481, 555] {
            let error =
                run_fixture_program(task_projection_fixture(expression.clone(), mode), version)
                    .unwrap_err();
            assert!(error.contains(expected), "Program {version}: {error}");
            let (output, _) =
                task_projection_fixture(expression.clone(), mode).execute_version(version, false);
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains(expected));
        }
    }
}

#[test]
fn task_projection_preserves_zero_index_handles_and_the_500_path() {
    for (version, expression, mode, expected) in [
        (555, cell(b'#', 67, 0), 3, "67\n"),
        (500, cell(b'#', 42, 1), 3, "7341\n"),
        (500, cell(b'@', 43, 1), 1, "19\n"),
    ] {
        assert_eq!(
            run_fixture_program(task_projection_fixture(expression.clone(), mode), version),
            Ok(expected.into())
        );
        assert_eq!(
            task_projection_fixture(expression, mode)
                .run_version(version, false)
                .0,
            expected
        );
    }
}
