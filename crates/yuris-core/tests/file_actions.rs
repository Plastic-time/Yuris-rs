use std::collections::HashMap;
use std::io;

use yuris_core::vm::{Effect, Error, FileAction, Host, Limits, Program, Site, Stop};
use yuris_core::ybn::{
    Argument, Command, CommandArgument, Commands, Label, Labels, Script, Variables,
};

// FILEACT operands in the order of every 481 and 555 table.
const NAMES: [&[u8]; 18] = [
    b"FILE",
    b"FILE2",
    b"FOLDER",
    b"CREATE",
    b"COPY",
    b"DELETE",
    b"EXEC",
    b"EXEC2",
    b"PARAM",
    b"SET",
    b"ID",
    b"IDNO",
    b"BMP",
    b"PNG",
    b"JPG",
    b"WEBP",
    b"CGCASH",
    b"SOUNDCASH",
];

// Four-leaf's table.
const NAMES_247: [&[u8]; 7] = [
    b"FILE", b"FILE2", b"FOLDER", b"COPY", b"DELETE", b"EXEC", b"PARAM",
];

// euphoria's table.
const NAMES_500: [&[u8]; 16] = [
    b"FILE",
    b"FILE2",
    b"FOLDER",
    b"CREATE",
    b"COPY",
    b"DELETE",
    b"EXEC",
    b"EXEC2",
    b"PARAM",
    b"SET",
    b"ID",
    b"BMP",
    b"PNG",
    b"JPG",
    b"CGCASH",
    b"SOUNDCASH",
];

fn names(version: u32) -> &'static [&'static [u8]] {
    match version {
        247 => &NAMES_247,
        500 => &NAMES_500,
        _ => &NAMES,
    }
}

type Field = (&'static [u8], u8, Vec<u8>);

fn field(name: &'static [u8], value: &[u8]) -> Field {
    let token = |kind: u8, payload: &[u8]| {
        [
            vec![kind],
            (payload.len() as u16).to_le_bytes().to_vec(),
            payload.to_vec(),
        ]
        .concat()
    };
    match value {
        [b'"', ..] => (name, 3, token(b'M', value)),
        _ => (name, 1, token(b'L', &value.parse_ascii_i64().to_le_bytes())),
    }
}

trait Number {
    fn parse_ascii_i64(&self) -> i64;
}

impl Number for [u8] {
    fn parse_ascii_i64(&self) -> i64 {
        std::str::from_utf8(self).unwrap().parse().unwrap()
    }
}

#[derive(Default)]
struct Probe {
    actions: Vec<(Vec<u8>, Vec<u8>)>,
    refuse: Option<&'static [u8]>,
    fallbacks: usize,
}

impl Host for Probe {
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn file_action(&mut self, action: FileAction<'_>) -> io::Result<bool> {
        let (kind, path): (&'static [u8], Vec<u8>) = match action {
            FileAction::CreateFolder(folder) => (b"create", folder.to_vec()),
            FileAction::Copy { from, to } => (b"copy", [from, b">", to].concat()),
            FileAction::DeleteFile(file) => (b"delete", file.to_vec()),
            FileAction::RemoveFolder(folder) => (b"remove", folder.to_vec()),
        };
        self.actions.push((kind.to_vec(), path));
        Ok(self.refuse != Some(kind))
    }

    fn effect(&mut self, command: &Command<'_>, _: &Script, _: &[Argument]) -> Effect {
        assert_eq!(command.name, b"FILEACT");
        self.fallbacks += 1;
        Effect::Ignore
    }
}

fn run(
    version: u32,
    refuse: Option<&'static [u8]>,
    steps: &[&[Field]],
) -> (Result<Stop, Error>, Probe) {
    let commands = Commands {
        reserved: 0,
        commands: vec![
            Command {
                name: b"FILEACT",
                arguments: names(version)
                    .iter()
                    .map(|&name| CommandArgument {
                        name,
                        type_code: 0,
                        flags: 0,
                    })
                    .collect(),
            },
            Command {
                name: b"END",
                arguments: vec![],
            },
        ],
        trailing: &[],
    };
    let bytes = script(version, steps);
    let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
    let labels = Labels {
        buckets: [0; 256],
        labels: vec![Label {
            name: b"SYSTEM_START",
            checksum: 0,
            instruction: 0,
            script_id: 1,
            if_depth: 0,
            loop_depth: 0,
        }],
    };
    let variables = Variables { variables: vec![] };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    let mut host = Probe {
        refuse,
        ..Probe::default()
    };
    let result = program.run(&mut host, Limits::default());
    (result, host)
}

/// One FILEACT per step, then END. 247 and 290 keep their operand
/// descriptors inline after each instruction.
fn script(version: u32, steps: &[&[Field]]) -> Vec<u8> {
    let inline = matches!(version, 247 | 290);
    let (mut code, mut args, mut data) = (Vec::new(), Vec::new(), Vec::<u8>::new());
    for (line, fields) in steps.iter().enumerate() {
        code.extend([0, fields.len() as u8]);
        if inline {
            code.extend((line as u32 + 1).to_le_bytes());
        } else {
            code.extend([0, 0]);
        }
        for (name, kind, payload) in fields.iter() {
            let id = names(version).iter().position(|n| n == name).unwrap() as u16;
            let descriptor = if inline { &mut code } else { &mut args };
            descriptor.extend(id.to_le_bytes());
            descriptor.extend([*kind, 0]);
            descriptor.extend((payload.len() as u32).to_le_bytes());
            descriptor.extend((data.len() as u32).to_le_bytes());
            data.extend(payload);
        }
    }
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(version.to_le_bytes());
    if inline {
        code.extend([1, 0]);
        code.extend((steps.len() as u32 + 1).to_le_bytes());
        for value in [code.len() as u32, data.len() as u32, 32 + code.len() as u32] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.resize(32, 0);
        bytes.extend(code);
        bytes.extend(data);
        return bytes;
    }
    code.extend([1, 0, 0, 0]);
    let count = steps.len() as u32 + 1;
    for value in [
        count,
        code.len() as u32,
        args.len() as u32,
        data.len() as u32,
        count * 4,
        0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(code);
    bytes.extend(args);
    bytes.extend(data);
    bytes.resize(bytes.len() + count as usize * 4, 0);
    bytes
}

fn actions(probe: &Probe) -> Vec<(&[u8], &[u8])> {
    probe
        .actions
        .iter()
        .map(|(kind, path)| (kind.as_slice(), path.as_slice()))
        .collect()
}

#[test]
fn one_command_runs_create_copy_and_delete_in_native_order() {
    for version in [481, 555] {
        let (result, probe) = run(
            version,
            None,
            &[&[
                field(b"DELETE", b"0"),
                field(b"COPY", b"0"),
                field(b"CREATE", b"0"),
                field(b"FILE2", b"\"Save/B.SD\""),
                field(b"FOLDER", b"\"Save\\Sub\""),
                field(b"FILE", b"\"SAVE/A.sd\""),
            ]],
        );
        assert!(matches!(result, Ok(Stop::End)), "{result:?}");
        assert_eq!(
            actions(&probe),
            [
                (b"create".as_slice(), b"save\\sub\\".as_slice()),
                (b"copy", b"save\\a.sd>save\\b.sd"),
                (b"delete", b"save\\a.sd"),
                (b"remove", b"save\\sub\\"),
            ],
            "version {version}"
        );
        assert_eq!(probe.fallbacks, 0);
    }
}

#[test]
fn normalization_leaves_cp932_pairs_alone() {
    // 0x95 0x5c and 0x81 0x41 are pairs: their trail bytes are no separator
    // and no capital letter. The folder still needs its own separator.
    let (result, probe) = run(
        555,
        None,
        &[
            &[
                field(b"DELETE", b"1"),
                field(b"FILE", b"\"\x95\x5c/\x81AB\""),
                field(b"FOLDER", b"\"\x95\x5c\""),
            ],
            &[field(b"CREATE", b"1"), field(b"FOLDER", b"\"Dir/\"")],
        ],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [
            (b"delete".as_slice(), b"\x95\x5c\\\x81Ab".as_slice()),
            (b"remove", b"\x95\x5c\\"),
            (b"create", b"dir\\"),
        ]
    );
}

#[test]
fn a_declined_operation_stops_the_rest_of_the_command() {
    let copy_then_delete: &[Field] = &[
        field(b"COPY", b"1"),
        field(b"DELETE", b"1"),
        field(b"FILE", b"\"save/a.sd\""),
        field(b"FILE2", b"\"a.sd\""),
    ];
    let (result, probe) = run(555, Some(b"copy"), &[copy_then_delete]);
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [(b"copy".as_slice(), b"save\\a.sd>a.sd".as_slice())]
    );
    assert_eq!(probe.fallbacks, 1);
}

#[test]
fn caches_finish_and_programs_exports_and_other_versions_fall_back() {
    let cache: &[Field] = &[field(b"FILE", b"\"cg/a\""), field(b"CGCASH", b"2")];
    let sound: &[Field] = &[field(b"FILE", b"\"se/a\""), field(b"SOUNDCASH", b"1")];
    let program: &[Field] = &[
        field(b"EXEC", b"1"),
        field(b"DELETE", b"1"),
        field(b"FILE", b"\"save/a.sd\""),
        field(b"PARAM", b"\"x\""),
    ];
    let waited: &[Field] = &[field(b"EXEC2", b"1"), field(b"FILE", b"\"save/a.sd\"")];
    let export: &[Field] = &[
        field(b"ID", b"\"node\""),
        field(b"JPG", b"1"),
        field(b"DELETE", b"1"),
        field(b"FILE", b"\"save/a.sd\""),
    ];
    let (result, probe) = run(555, None, &[cache, sound, program, waited, export]);
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [(b"delete".as_slice(), b"save\\a.sd".as_slice())]
    );
    assert_eq!(probe.fallbacks, 3);
}

#[test]
fn version_247_copies_and_removes_only_the_folder() {
    // Four-leaf `0x4210f4`: no CREATE, no DeleteFileA, and FOLDER keeps its
    // spelling apart from case and separators.
    let (result, probe) = run(
        247,
        None,
        &[&[
            field(b"DELETE", b"0"),
            field(b"COPY", b"0"),
            field(b"FILE", b"\"Save/A.SD\""),
            field(b"FILE2", b"\"save/B.sd\""),
            field(b"FOLDER", b"\"Save/Old\""),
        ]],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [
            (b"copy".as_slice(), b"save\\a.sd>save\\b.sd".as_slice()),
            (b"remove", b"save\\old"),
        ]
    );
    assert_eq!(probe.fallbacks, 0);
}

#[test]
fn version_500_deletes_the_save_with_its_extension() {
    // euphoria `0x432de1`: `.sd` is added unless the name ends with it. The
    // copy before it still uses the name as written.
    let (result, probe) = run(
        500,
        None,
        &[
            &[
                field(b"DELETE", b"1"),
                field(b"FILE", b"\"save/save50001.SD\""),
            ],
            &[
                field(b"COPY", b"1"),
                field(b"DELETE", b"1"),
                field(b"FILE", b"\"save/Save3\""),
                field(b"FILE2", b"\"save/save4\""),
            ],
            &[field(b"DELETE", b"1"), field(b"FILE", b"\"save/x.txt\"")],
            &[field(b"CREATE", b"1"), field(b"FOLDER", b"\"Save\"")],
            &[field(b"FILE", b"\"cg/a\""), field(b"CGCASH", b"2")],
        ],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [
            (b"delete".as_slice(), b"save\\save50001.sd".as_slice()),
            (b"copy", b"save\\save3>save\\save4"),
            (b"delete", b"save\\save3.sd"),
            (b"delete", b"save\\x.txt.sd"),
            (b"create", b"save\\"),
        ]
    );
    assert_eq!(probe.fallbacks, 0);
}

#[test]
fn create_without_a_folder_stops_like_the_engine() {
    let (result, probe) = run(
        481,
        None,
        &[&[field(b"CREATE", b"1"), field(b"FILE", b"\"a\"")]],
    );
    let error = result.unwrap_err().to_string();
    assert!(error.contains("FILEACT CREATE without FOLDER"), "{error}");
    assert!(probe.actions.is_empty());
}
