use std::collections::HashMap;
use std::io;

use yuris_core::vm::{
    Effect, Error, FileAction, FileCase, Host, ImageFormat, Limits, Program, Site, Stop,
};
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

// eroge's table: no SET or WEBP, and NO instead of IDNO.
const NAMES_290: [&[u8]; 16] = [
    b"FILE",
    b"FILE2",
    b"FOLDER",
    b"CREATE",
    b"COPY",
    b"DELETE",
    b"EXEC",
    b"EXEC2",
    b"PARAM",
    b"ID",
    b"NO",
    b"BMP",
    b"PNG",
    b"JPG",
    b"CGCASH",
    b"SOUNDCASH",
];

fn names(version: u32) -> &'static [&'static [u8]] {
    match version {
        247 => &NAMES_247,
        290 => &NAMES_290,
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
    case: Option<FileCase>,
    fallbacks: usize,
    exports: Vec<(Vec<u8>, ImageFormat, u8)>,
}

impl Host for Probe {
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn file_action(&mut self, action: FileAction<'_>) -> io::Result<bool> {
        let (kind, path): (&'static [u8], Vec<u8>) = match action {
            FileAction::ExportImage {
                id,
                file,
                format,
                setting,
            } => {
                self.exports.push((id.to_vec(), format, setting));
                (b"export", file.to_vec())
            }
            FileAction::CreateFolder(folder) => (b"create", folder.to_vec()),
            FileAction::Copy { from, to } => (b"copy", [from, b">", to].concat()),
            FileAction::DeleteFile(file) => (b"delete", file.to_vec()),
            FileAction::RemoveFolder(folder) => (b"remove", folder.to_vec()),
            FileAction::OpenUrl(url) => (b"open-url", url.to_vec()),
            FileAction::OpenFolder(folder) => (b"open-folder", folder.to_vec()),
        };
        self.actions.push((kind.to_vec(), path));
        Ok(self.refuse != Some(kind))
    }

    fn file_action_case(&self) -> Option<FileCase> {
        self.case
    }

    fn layer(
        &mut self,
        id: &[u8],
        _: i64,
        _: yuris_core::vm::LayerOperation<'_>,
    ) -> io::Result<Option<i64>> {
        Ok(if id == b"missing" {
            Some(0)
        } else if id.starts_with(b"image") || id == b".3" {
            Some(1)
        } else {
            None
        })
    }

    fn effect(&mut self, command: &Command<'_>, _: &Script, _: &[Argument]) -> Effect {
        assert_eq!(command.name, b"FILEACT");
        self.fallbacks += 1;
        Effect::Ignore
    }
}

#[test]
fn missing_export_source_ends_the_command_before_delete() {
    let (result, probe) = run(
        555,
        None,
        &[&[
            field(b"ID", b"\"missing\""),
            field(b"FILE", b"\"save/kept.sd\""),
            field(b"DELETE", b"1"),
        ]],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert!(probe.actions.is_empty());
    assert_eq!(probe.fallbacks, 0, "a missing export node ends FILEACT");
}

#[test]
fn export_selectors_settings_and_extensions_follow_the_native_chain() {
    let cases: &[(&[Field], ImageFormat, u8, &[u8])] = &[
        (&[], ImageFormat::Png, 5, b"save\\out.png"),
        (
            &[field(b"BMP", b"1")],
            ImageFormat::Bmp,
            0,
            b"save\\out.bmp",
        ),
        (
            &[field(b"BMP", b"0"), field(b"JPG", b"2")],
            ImageFormat::Png,
            5,
            b"save\\out.png",
        ),
        (
            &[
                field(b"BMP", b"1"),
                field(b"PNG", b"1"),
                field(b"JPG", b"1"),
            ],
            ImageFormat::Jpeg,
            90,
            b"save\\out.jpg",
        ),
        (
            &[field(b"PNG", b"1"), field(b"SET", b"-1")],
            ImageFormat::Png,
            0,
            b"save\\out.png",
        ),
        (
            &[field(b"SET", b"9223372036854775807")],
            ImageFormat::Png,
            9,
            b"save\\out.png",
        ),
        (
            &[field(b"JPG", b"1"), field(b"SET", b"-9223372036854775808")],
            ImageFormat::Jpeg,
            1,
            b"save\\out.jpg",
        ),
        (
            &[field(b"JPG", b"1"), field(b"SET", b"101")],
            ImageFormat::Jpeg,
            100,
            b"save\\out.jpg",
        ),
    ];
    for version in [290, 481, 500, 555] {
        for (extra, format, setting, file) in cases {
            if !names(version).contains(&b"SET".as_slice())
                && extra.iter().any(|(name, ..)| *name == b"SET")
            {
                continue;
            }
            let mut fields = vec![
                field(b"ID", b"\"image\""),
                field(b"FILE", b"\"Save/OUT\""),
                field(b"DELETE", b"0"),
            ];
            fields.extend_from_slice(extra);
            let (result, probe) = run(version, None, &[&fields]);
            assert!(matches!(result, Ok(Stop::End)), "{version}: {result:?}");
            assert_eq!(probe.exports, [(b"image".to_vec(), *format, *setting)]);
            let delete = if version == 500 {
                [*file, b".sd"].concat()
            } else {
                file.to_vec()
            };
            assert_eq!(
                probe.actions,
                [
                    (b"export".to_vec(), file.to_vec()),
                    (b"delete".to_vec(), delete)
                ]
            );
            assert_eq!(probe.fallbacks, 0);
        }
    }
}

#[test]
fn numbered_exports_keep_id_bytes_and_update_the_file_seen_by_copy_and_exec() {
    for version in [290, 481, 555] {
        let number = if version == 290 {
            b"NO".as_slice()
        } else {
            b"IDNO"
        };
        let (result, probe) = run_case(
            version,
            None,
            Some(FileCase::BeforeFileSteps),
            &[&[
                field(b"ID", b"\"image\""),
                field(number, b"0"),
                field(b"FILE", b"\"Save/Already.PNG\""),
                field(b"FILE2", b"\"save/copy.png\""),
                field(b"COPY", b"1"),
                field(b"EXEC", b"1"),
            ]],
        );
        assert!(matches!(result, Ok(Stop::End)), "{result:?}");
        assert_eq!(probe.exports, [(b"image.0".to_vec(), ImageFormat::Png, 5)]);
        assert_eq!(
            actions(&probe),
            [
                (b"export".as_slice(), b"save\\already.png".as_slice()),
                (b"copy", b"save\\already.png>save\\copy.png"),
                (b"open-folder", b"save\\already.png"),
            ]
        );
    }
    let (_, probe) = run(
        290,
        None,
        &[&[
            field(b"NO", b"3"),
            field(b"FILE", b"\"out.jpeg\""),
            field(b"JPG", b"1"),
        ]],
    );
    assert_eq!(probe.exports, [(b".3".to_vec(), ImageFormat::Jpeg, 90)]);
    assert_eq!(
        actions(&probe),
        [(b"export".as_slice(), b"out.jpeg.jpg".as_slice())]
    );
}

#[test]
fn webp_uses_the_last_selector_and_declined_exports_stop_later_operations() {
    for (value, setting) in [("-1", 0), ("90", 90), ("101", 101), ("102", 101)] {
        let (_, probe) = run(
            555,
            Some(b"export"),
            &[&[
                field(b"ID", b"\"image\""),
                field(b"FILE", b"\"out\""),
                field(b"BMP", b"1"),
                field(b"PNG", b"1"),
                field(b"JPG", b"1"),
                field(b"WEBP", b"1"),
                field(b"SET", value.as_bytes()),
                field(b"DELETE", b"1"),
            ]],
        );
        assert_eq!(
            probe.exports,
            [(b"image".to_vec(), ImageFormat::WebP, setting)]
        );
        assert_eq!(
            actions(&probe),
            [(b"export".as_slice(), b"out.webp".as_slice())]
        );
        assert_eq!(probe.fallbacks, 1);
    }
    let (_, probe) = run(
        555,
        None,
        &[&[field(b"ID", b"\"image\""), field(b"DELETE", b"1")]],
    );
    assert!(probe.actions.is_empty());
    assert_eq!(probe.fallbacks, 0);
}

fn run(
    version: u32,
    refuse: Option<&'static [u8]>,
    steps: &[&[Field]],
) -> (Result<Stop, Error>, Probe) {
    run_case(version, refuse, None, steps)
}

fn run_case(
    version: u32,
    refuse: Option<&'static [u8]>,
    case: Option<FileCase>,
    steps: &[&[Field]],
) -> (Result<Stop, Error>, Probe) {
    run_with_number_flag(version, refuse, case, 0, steps)
}

fn run_with_number_flag(
    version: u32,
    refuse: Option<&'static [u8]>,
    case: Option<FileCase>,
    number_flag: u8,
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
                        flags: if matches!(name, b"IDNO" | b"NO") {
                            number_flag
                        } else {
                            0
                        },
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
        case,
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
fn create_without_a_folder_skips_only_the_folder() {
    // The engine crashes on the missing FOLDER. The later steps still run.
    for version in [290, 481, 500, 555] {
        let (result, probe) = run(
            version,
            None,
            &[&[
                field(b"CREATE", b"1"),
                field(b"COPY", b"1"),
                field(b"DELETE", b"1"),
                field(b"FILE", b"\"save/a.sd\""),
                field(b"FILE2", b"\"save/b.sd\""),
            ]],
        );
        assert!(matches!(result, Ok(Stop::End)), "{version}: {result:?}");
        assert_eq!(
            actions(&probe),
            [
                (b"copy".as_slice(), br"save\a.sd>save\b.sd".as_slice()),
                (b"delete", br"save\a.sd"),
            ],
            "{version}"
        );
        assert_eq!(probe.fallbacks, 0, "{version}");
    }
}

fn quoted(text: &str) -> Vec<u8> {
    format!("\"{text}\"").into_bytes()
}

#[test]
fn exec_hands_web_pages_and_local_paths_to_the_host() {
    let page = quoted("https://Example.com/A?q=1#top");
    let folder = quoted("Save/Pictures/");
    let drive = quoted("C:/Games/Title/");
    // One leading separator is the current drive, not a share or device.
    let rooted = quoted("/Games/Title/");
    let (result, probe) = run_case(
        555,
        None,
        Some(FileCase::OnRead),
        &[
            &[field(b"EXEC", b"0"), field(b"FILE", &page)],
            &[
                field(b"EXEC", b"1"),
                field(b"FILE", &folder),
                field(b"PARAM", b"\"\""),
            ],
            &[field(b"EXEC", b"1"), field(b"FILE", &drive)],
            &[field(b"EXEC", b"1"), field(b"FILE", &rooted)],
            // An empty FILE skips ShellExecuteExA.
            &[field(b"EXEC", b"1"), field(b"FILE", b"\"\"")],
        ],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [
            (
                b"open-url".as_slice(),
                br"https:\\example.com\a?q=1#top".as_slice()
            ),
            (b"open-folder", br"save\pictures\"),
            (b"open-folder", br"c:\games\title\"),
            (b"open-folder", br"\games\title\"),
        ]
    );
    assert_eq!(probe.fallbacks, 0);
}

#[test]
fn exec_keeps_the_case_only_where_the_build_does() {
    let page = quoted("https://forms.gle/AbC/");
    let exec: &[Field] = &[field(b"EXEC", b"1"), field(b"FILE", &page)];
    // Sacrifice lowers FILE for SOUNDCASH and a nonzero CGCASH, not for EXEC.
    let sound: &[Field] = &[
        field(b"EXEC", b"1"),
        field(b"SOUNDCASH", b"0"),
        field(b"FILE", &page),
    ];
    let idle_cache: &[Field] = &[
        field(b"EXEC", b"1"),
        field(b"CGCASH", b"0"),
        field(b"FILE", &page),
    ];
    let cache: &[Field] = &[
        field(b"EXEC", b"1"),
        field(b"CGCASH", b"2"),
        field(b"FILE", &page),
    ];
    // COPY and DELETE lower FILE as well; EXEC after them gets that
    // spelling. Alone, EXEC hands a folder on as written.
    let copied: &[Field] = &[
        field(b"EXEC", b"1"),
        field(b"COPY", b"1"),
        field(b"FILE", b"\"Save/A.sd\""),
        field(b"FILE2", b"\"save/b.sd\""),
    ];
    let deleted: &[Field] = &[
        field(b"EXEC", b"1"),
        field(b"DELETE", b"1"),
        field(b"FILE", b"\"Save/C.sd\""),
    ];
    let folder = quoted("Save/Pictures/");
    let spelled: &[Field] = &[field(b"EXEC", b"1"), field(b"FILE", &folder)];
    let (result, probe) = run_case(
        555,
        None,
        Some(FileCase::BeforeFileSteps),
        &[exec, sound, idle_cache, cache, copied, deleted, spelled],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [
            (
                b"open-url".as_slice(),
                br"https:\\forms.gle\AbC\".as_slice()
            ),
            (b"open-url", br"https:\\forms.gle\abc\"),
            (b"open-url", br"https:\\forms.gle\AbC\"),
            (b"open-url", br"https:\\forms.gle\abc\"),
            (b"copy", br"save\a.sd>save\b.sd"),
            (b"open-folder", br"save\a.sd"),
            (b"delete", br"save\c.sd"),
            (b"open-folder", br"save\c.sd"),
            (b"open-folder", br"Save\Pictures\"),
        ]
    );
    // An unknown build is trusted with a page only where both spellings
    // agree. Windows paths ignore case, so a folder opens either way.
    let lower = quoted("https://forms.gle/abc/");
    let (result, probe) = run_case(
        555,
        None,
        None,
        &[
            exec,
            &[field(b"EXEC", b"1"), field(b"FILE", &lower)],
            &[field(b"EXEC", b"1"), field(b"FILE", &folder)],
        ],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [
            (
                b"open-url".as_slice(),
                br"https:\\forms.gle\abc\".as_slice()
            ),
            (b"open-folder", br"save\pictures\"),
        ]
    );
    assert_eq!(probe.fallbacks, 1);
}

#[test]
fn exec_declines_programs_parameters_and_other_targets() {
    let declined = [
        "Tools/Editor.exe|https://example.com/",
        "IExplorer|https://example.com/",
        "IExplore|mailto:someone@example.com",
        "IExplore|https://a b/",
        "IExplore|https://example.com/ -k",
        "readme.txt|/j1",
        "mailto:someone@example.com|",
        "file:///c:/games/|",
        "shell:startup|",
        "//server/share/|",
        r"\\?\c:\games\|",
        "c:games|",
        "http:example.com|",
        "https://|",
        "https:///example.com/|",
        "https:/example.com/|",
        "https://a b/|",
        "https://a\"b/|",
        "https://\u{3042}/|",
        "Save\tA|",
        "C:/Save/x:y|",
        "1:/Save|",
    ];
    let files: Vec<_> = declined
        .iter()
        .map(|entry| entry.split_once('|').unwrap())
        .map(|(file, param)| (quoted(file), quoted(param)))
        .collect();
    let mut steps: Vec<Vec<Field>> = files
        .iter()
        .map(|(file, param)| {
            vec![
                field(b"EXEC", b"1"),
                field(b"FILE", file),
                field(b"PARAM", param),
            ]
        })
        .collect();
    // EXEC2 would wait for the process; an empty FILE starts nothing.
    let page = quoted("https://example.com/");
    steps.push(vec![field(b"EXEC2", b"1"), field(b"FILE", &page)]);
    steps.push(vec![field(b"EXEC2", b"1"), field(b"FILE", b"\"\"")]);
    let steps: Vec<&[Field]> = steps.iter().map(Vec::as_slice).collect();
    let (result, probe) = run_case(555, None, Some(FileCase::OnRead), &steps);
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert!(probe.actions.is_empty(), "{:?}", actions(&probe));
    assert_eq!(probe.fallbacks, declined.len() + 1);
    // A path the host will not open stays with the stub as well.
    let folder = quoted("save");
    let (result, probe) = run_case(
        481,
        Some(b"open-folder"),
        Some(FileCase::OnRead),
        &[&[field(b"EXEC", b"1"), field(b"FILE", &folder)]],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [(b"open-folder".as_slice(), b"save".as_slice())]
    );
    assert_eq!(probe.fallbacks, 1);
}

#[test]
fn internet_explorer_opens_its_page_parameter() {
    // Title menus pass the page to IExplore, as Drapri `ES.STARTWEB` mode 0
    // and eroge `es.SceneTitle.Web` do. PARAM keeps the script's spelling.
    let page = quoted("http://www.Example.net/Form?A=1");
    let full = quoted("C:/Program Files/Internet Explorer/IEXPLORE.EXE");
    // A drive-relative name, and a scheme in capitals.
    let drive = quoted("C:IExplore.exe");
    let loud = quoted("HTTPS://Example.com/");
    for (version, case) in [
        (290, Some(FileCase::OnRead)),
        (481, Some(FileCase::OnRead)),
        (500, Some(FileCase::OnRead)),
        (555, Some(FileCase::BeforeFileSteps)),
        // The program name does not depend on the build's spelling.
        (555, None),
    ] {
        let (result, probe) = run_case(
            version,
            None,
            case,
            &[
                &[
                    field(b"EXEC", b"1"),
                    field(b"FILE", b"\"IExplore\""),
                    field(b"PARAM", &page),
                ],
                &[
                    field(b"EXEC", b"1"),
                    field(b"FILE", &full),
                    field(b"PARAM", &page),
                ],
                &[
                    field(b"EXEC", b"1"),
                    field(b"FILE", &drive),
                    field(b"PARAM", &loud),
                ],
            ],
        );
        assert!(matches!(result, Ok(Stop::End)), "{version}: {result:?}");
        let opened = b"http://www.Example.net/Form?A=1".as_slice();
        assert_eq!(
            actions(&probe),
            [
                (b"open-url".as_slice(), opened),
                (b"open-url", opened),
                (b"open-url", b"HTTPS://Example.com/"),
            ],
            "{version}"
        );
        assert_eq!(probe.fallbacks, 0, "{version}");
    }
}

#[test]
fn version_247_gives_a_page_only_to_an_explicit_browser_program() {
    // `.exe` goes to CreateProcessA with FILE and PARAM. Without the
    // extension ShellExecuteA drops PARAM and gets the bare name.
    let page = quoted("https://example.com/");
    let (result, probe) = run_case(
        247,
        None,
        Some(FileCase::OnRead),
        &[
            &[
                field(b"EXEC", b"1"),
                field(b"FILE", b"\"IExplore.exe\""),
                field(b"PARAM", &page),
            ],
            &[
                field(b"EXEC", b"1"),
                field(b"FILE", b"\"IExplore\""),
                field(b"PARAM", &page),
            ],
            &[field(b"EXEC", b"1"), field(b"FILE", b"\"IExplore.exe\"")],
        ],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [
            (b"open-url".as_slice(), b"https://example.com/".as_slice()),
            (b"open-folder", b"iexplore"),
        ]
    );
    assert_eq!(probe.fallbacks, 1);
}

#[test]
fn version_247_ignores_parameters_but_never_starts_a_program() {
    let page = quoted("https://example.com/");
    let program = quoted("Tools/Editor.EXE");
    // The extension comes from the last dot of the file name alone.
    let versioned = quoted("Tools.v1/Tool.v2.exe");
    let manual = quoted("Data.exe/Manual");
    let (result, probe) = run_case(
        247,
        None,
        Some(FileCase::OnRead),
        &[
            &[
                field(b"EXEC", b"1"),
                field(b"FILE", &page),
                field(b"PARAM", b"\"x\""),
            ],
            &[field(b"EXEC", b"1"), field(b"FILE", &program)],
            &[field(b"EXEC", b"1"), field(b"FILE", &versioned)],
            &[field(b"EXEC", b"1"), field(b"FILE", &manual)],
            // The engine hands the empty name to ShellExecuteA.
            &[field(b"EXEC", b"1"), field(b"FILE", b"\"\"")],
        ],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [
            (b"open-url".as_slice(), br"https:\\example.com\".as_slice()),
            (b"open-folder", br"data.exe\manual"),
        ]
    );
    assert_eq!(probe.fallbacks, 3);
}

#[test]
fn version_500_exec_after_delete_sees_the_longer_name() {
    let (result, probe) = run_case(
        500,
        None,
        None,
        &[&[
            field(b"EXEC", b"1"),
            field(b"DELETE", b"1"),
            field(b"FILE", b"\"Save\""),
        ]],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [
            (b"delete".as_slice(), b"save.sd".as_slice()),
            (b"open-folder", b"save.sd"),
        ]
    );
}

#[test]
fn version_500_adds_the_save_extension_only_for_delete() {
    // `0x432de1` sits inside the DELETE branch; EXEC alone keeps FILE.
    let page = quoted("https://example.com/");
    let (result, probe) = run_case(
        500,
        None,
        Some(FileCase::OnRead),
        &[
            &[field(b"EXEC", b"1"), field(b"FILE", &page)],
            // An empty FILE starts nothing.
            &[field(b"EXEC", b"1"), field(b"FILE", b"\"\"")],
            &[field(b"EXEC2", b"1"), field(b"FILE", b"\"\"")],
        ],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        actions(&probe),
        [(b"open-url".as_slice(), br"https:\\example.com\".as_slice())]
    );
    assert_eq!(probe.fallbacks, 0);
}

#[test]
fn exec_without_a_file_completes_after_the_file_steps() {
    // The engine reads the missing FILE through a null pointer and crashes.
    // Nothing starts, as for an empty FILE. Only 247 records a stub for an
    // empty FILE, after its failed ShellExecuteA.
    for version in [247, 290, 481, 500, 555] {
        let mut steps = vec![vec![
            field(b"DELETE", b"1"),
            field(b"FOLDER", b"\"save/x\""),
            field(b"EXEC", b"1"),
            field(b"PARAM", b"\"https://example.com/\""),
        ]];
        // 247 has no EXEC2.
        if version != 247 {
            steps.push(vec![field(b"EXEC2", b"1")]);
        }
        let steps: Vec<&[Field]> = steps.iter().map(Vec::as_slice).collect();
        let (result, probe) = run(version, None, &steps);
        assert!(matches!(result, Ok(Stop::End)), "{version}: {result:?}");
        let folder = if version == 247 {
            br"save\x".as_slice()
        } else {
            br"save\x\"
        };
        assert_eq!(
            actions(&probe),
            [(b"remove".as_slice(), folder)],
            "{version}"
        );
        assert_eq!(probe.fallbacks, usize::from(version == 247), "{version}");
    }
}

#[test]
fn export_number_flags_check_both_native_lower_bounds() {
    for version in [290, 481, 555] {
        let number = if version == 290 {
            b"NO".as_slice()
        } else {
            b"IDNO"
        };
        for (flag, minimum) in [(1, 0i64), (2, 1)] {
            for value in [i64::MIN, minimum - 1, minimum] {
                let fields = [
                    field(b"ID", b"\"image\""),
                    field(number, value.to_string().as_bytes()),
                    field(b"FILE", b"\"output\""),
                ];
                let (result, probe) = run_with_number_flag(version, None, None, flag, &[&fields]);
                if value < minimum {
                    assert!(
                        matches!(
                            result,
                            Err(Error {
                                fault: yuris_core::vm::Fault::Invalid("export image number range"),
                                ..
                            })
                        ),
                        "flag {flag}, value {value}: {result:?}"
                    );
                    assert!(probe.actions.is_empty());
                } else {
                    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
                    assert_eq!(probe.exports.len(), 1);
                }
            }
        }
    }
}
