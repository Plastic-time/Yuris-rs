use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "ybn/asset_order.rs"]
mod asset_order;
#[path = "ybn/c3.rs"]
mod c3;
#[cfg(windows)]
#[path = "ybn/calendar.rs"]
mod calendar;
mod common;
#[path = "ybn/image_export.rs"]
mod image_export;
#[path = "ybn/math3d.rs"]
mod math3d;
#[path = "ybn/native_math.rs"]
mod native_math;
#[cfg(windows)]
#[path = "ybn/oracle.rs"]
mod oracle;
#[path = "ybn/save.rs"]
mod save;
#[path = "ybn/scan.rs"]
mod scan;
#[path = "ybn/sound.rs"]
mod sound;
#[path = "ybn/ymv.rs"]
mod ymv;

const KEY: u32 = 0x71cc_9320;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().canonicalize().unwrap();
        loop {
            let index = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("yuris-ybn-{}-{index}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("cannot create YBN test directory: {error}"),
            }
        }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(action: &str, input: &Path, tail: &[&OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_yuris"))
        .args(["ybn", action])
        .arg(input)
        .args(tail)
        .output()
        .unwrap()
}

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn file(magic: &[u8; 4]) -> Vec<u8> {
    let mut bytes = magic.to_vec();
    bytes.extend(481u32.to_le_bytes());
    bytes
}

fn script(code: &[[u8; 4]], descriptors: &[(u8, u32, u32)], resources: &[u8]) -> Vec<u8> {
    script_with_arguments(
        code,
        descriptors
            .iter()
            .map(|&(kind, size, offset)| (0, kind, size, offset)),
        resources,
    )
}

fn script_with_arguments(
    code: &[[u8; 4]],
    descriptors: impl ExactSizeIterator<Item = (u16, u8, u32, u32)>,
    resources: &[u8],
) -> Vec<u8> {
    let mut bytes = file(b"YSTB");
    for word in [
        code.len() as u32,
        4 * code.len() as u32,
        12 * descriptors.len() as u32,
        resources.len() as u32,
        4 * code.len() as u32,
        0,
    ] {
        bytes.extend(word.to_le_bytes());
    }
    let mut args = Vec::new();
    for (id, kind, size, offset) in descriptors {
        args.extend(id.to_le_bytes());
        args.extend([kind, 0]);
        args.extend(size.to_le_bytes());
        args.extend(offset.to_le_bytes());
    }
    let lines: Vec<u8> = (11u32..11 + code.len() as u32)
        .flat_map(u32::to_le_bytes)
        .collect();
    let key = KEY.to_le_bytes();
    for section in [code.as_flattened(), &args, resources, &lines] {
        bytes.extend(
            section
                .iter()
                .zip(key.iter().cycle())
                .map(|(byte, key)| byte ^ key),
        );
    }
    bytes
}

fn inline_script(
    version: u32,
    code: &[[u8; 2]],
    descriptors: impl IntoIterator<Item = (u16, u8, u32, u32)>,
    resources: &[u8],
) -> (Vec<u8>, Vec<u32>) {
    let mut positions = Vec::new();
    let mut instructions = Vec::new();
    let mut descriptors = descriptors.into_iter();
    for (line, header) in code.iter().enumerate() {
        positions.push(instructions.len() as u32);
        instructions.extend(header);
        instructions.extend((line as u32 + 1).to_le_bytes());
        for _ in 0..header[1] {
            let (id, kind, size, offset) = descriptors.next().unwrap();
            instructions.extend(id.to_le_bytes());
            instructions.extend([kind, 0]);
            instructions.extend(size.to_le_bytes());
            instructions.extend(offset.to_le_bytes());
        }
    }
    assert!(descriptors.next().is_none());
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(version.to_le_bytes());
    bytes.extend((instructions.len() as u32).to_le_bytes());
    bytes.extend((resources.len() as u32).to_le_bytes());
    bytes.extend((32 + instructions.len() as u32).to_le_bytes());
    bytes.resize(32, 0);
    for section in [instructions.as_slice(), resources] {
        bytes.extend(
            section
                .iter()
                .zip(KEY.to_le_bytes().into_iter().cycle())
                .map(|(byte, key)| byte ^ key),
        );
    }
    (bytes, positions)
}

fn run_bundle(
    folder: &Path,
    version: u32,
    command_count: u32,
    table: &[u8],
    entries: &[(&str, u32)],
    variables: &[u8],
    script: Vec<u8>,
) {
    let members = bundle(version, command_count, table, entries, variables, script);
    let pac = folder.join("pac");
    fs::create_dir(&pac).unwrap();
    write_archive(&pac.join("bn.ypf"), &members);
}

fn bundle(
    version: u32,
    command_count: u32,
    table: &[u8],
    entries: &[(&str, u32)],
    variables: &[u8],
    script: Vec<u8>,
) -> Vec<(&'static str, Vec<u8>)> {
    let header = |magic: &[u8; 4]| [*magic, version.to_le_bytes()].concat();
    let mut commands = header(b"YSCM");
    commands.extend(command_count.to_le_bytes());
    commands.extend(0u32.to_le_bytes());
    commands.extend(table);
    let mut labels = header(b"YSLB");
    labels.extend((entries.len() as u32).to_le_bytes());
    labels.extend([0; 1024]);
    for &(name, target) in entries {
        labels.push(name.len() as u8);
        labels.extend(name.as_bytes());
        labels.extend(0u32.to_le_bytes());
        labels.extend(target.to_le_bytes());
        labels.extend([1, 0, 0, 0]);
    }
    let mut vars = header(b"YSVR");
    vars.extend(variables);
    vec![
        ("ysc.ybn", whole(commands)),
        ("ysl.ybn", labels),
        ("ysv.ybn", vars),
        ("yst00001.ybn", script),
    ]
}

/// Fills a command table up to the size that its version has in real titles.
fn whole(mut table: Vec<u8>) -> Vec<u8> {
    let field = |at: usize| u32::from_le_bytes(table[at..at + 4].try_into().unwrap());
    let size: u32 = match field(4) {
        247 => 85,
        290 => 93,
        481 => 119,
        500 => 99,
        555 => 121,
        version => panic!("{version}"),
    };
    for _ in field(8)..size {
        table.extend(b"UNUSED\0\0");
    }
    table[8..12].copy_from_slice(&size.to_le_bytes());
    table
}

fn members() -> [(&'static str, Vec<u8>); 5] {
    let mut commands = file(b"YSCM");
    commands.extend([5, 0, 0, 0, 0, 0, 0, 0]);
    commands.extend(b"WORD\0\x01\0\x03\0GO\0\x01#\0\x02\0LET\0\x01V\0\0\0END\0\0IF\0\0");
    let mut labels = file(b"YSLB");
    labels.extend(1u32.to_le_bytes());
    labels.extend([0; 1024]);
    labels.extend(b"\x04done");
    labels.extend(0u32.to_le_bytes());
    labels.extend(3u32.to_le_bytes());
    labels.extend([1, 0, 0, 0]);
    let mut variables = file(b"YSVR");
    variables.extend([1, 0, 1, 1, 0, 0, 7, 0, 1, 0]);
    variables.extend(0i64.to_le_bytes());
    let main = script(
        &[[0, 1, 0, 0], [1, 1, 0, 0], [2, 1, 0, 0], [3, 0, 0, 0]],
        &[(0, 3, 0), (3, 9, 3), (1, 6, 12)],
        b"\x82\xa0\x0aM\x06\0\"done\"H\x03\0@\x07\0",
    );
    let no_args = script(&[[3, 0, 0, 0]], &[], b"");
    [
        ("ysc.ybn", commands),
        ("ysl.ybn", labels),
        ("ysv.ybn", variables),
        ("yst00001.ybn", main),
        ("yst00002.ybn", no_args),
    ]
}

fn write_archive(destination: &Path, members: &[(&str, Vec<u8>)]) {
    let names: Vec<_> = members
        .iter()
        .map(|(name, _)| format!("ysbin\\{name}"))
        .collect();
    let index_end = 32 + names.iter().map(|name| 27 + name.len()).sum::<usize>();
    let mut bytes = b"YPF\0".to_vec();
    bytes.extend(481u32.to_le_bytes());
    bytes.extend((members.len() as u32).to_le_bytes());
    bytes.extend((index_end as u32).to_le_bytes());
    bytes.resize(32, 0);
    let mut offset = index_end as u64;
    for (name, (_, member)) in names.iter().zip(members) {
        bytes.extend(common::murmur2(name.as_bytes()).to_le_bytes());
        let length = if name.len() == 13 {
            19
        } else {
            name.len() as u8
        };
        bytes.push(!length);
        bytes.extend(name.bytes().map(|byte| byte ^ 0xff));
        bytes.extend([0, 0]);
        bytes.extend((member.len() as u32).to_le_bytes());
        bytes.extend((member.len() as u32).to_le_bytes());
        bytes.extend(offset.to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        offset += member.len() as u64;
    }
    for (_, member) in members {
        bytes.extend(member);
    }
    fs::write(destination, bytes).unwrap();
}

#[test]
fn info_names_the_file_and_rejects_an_unverified_key() {
    let folder = Temp::new();
    let path = folder.0.join("missing.ybn");
    let output = run("info", &path, &[]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("missing.ybn: "), "{stderr}");

    let mut bytes = members()[3].1.clone();
    // Change the first instruction's argument count.
    bytes[33] ^= 1;
    fs::write(&path, bytes).unwrap();
    let output = run("info", &path, &[]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("missing.ybn: invalid YBN at 0x30 (derived key does not match"),
        "{stderr}"
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("xor_key"));
}

#[test]
fn info_prints_unknown_signatures_as_escaped_bytes() {
    let folder = Temp::new();
    let path = folder.0.join("unknown.ybn");
    fs::write(&path, b"Y\0\xff?").unwrap();
    let output = run("info", &path, &[]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(r#"unknown YBN signature "Y\x00\xff?""#)
    );
}

#[test]
fn info_displays_header_sizes_and_the_key_origin() {
    let folder = Temp::new();
    let path = folder.0.join("story.ybn");
    let entries = members();
    fs::write(&path, &entries[3].1).unwrap();
    let out = success(run("info", &path, &[]));
    for row in [
        "format\tYSTB",
        "version\t481",
        "instructions\t4",
        "instruction_bytes\t16",
        "argument_bytes\t36",
        "resource_bytes\t18",
        "line_bytes\t16",
        "xor_key\t0x71cc9320",
    ] {
        assert!(
            out.lines().any(|line| line == row),
            "missing {row:?} in {out}"
        );
    }
    fs::write(&path, &entries[4].1).unwrap();
    let out = success(run("info", &path, &[]));
    assert!(out.contains("xor_key\tunavailable from this file"));

    let mut unknown = entries[3].1.clone();
    unknown[4..8].copy_from_slice(&999u32.to_le_bytes());
    fs::write(&path, unknown).unwrap();
    let refused = run("info", &path, &[]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("unsupported YBN version 999"));
}

#[test]
fn disassembles_loose_and_packed_scripts_with_labels_and_variables() {
    let folder = Temp::new();
    let loose = folder.0.join("ysbin");
    fs::create_dir(&loose).unwrap();
    let entries = members();
    for (name, bytes) in &entries {
        fs::write(loose.join(name), bytes).unwrap();
    }
    let packed = folder.0.join("story.ypf");
    write_archive(&packed, &entries);

    let output = success(run("disasm", &loose, &[]));
    assert_eq!(output, success(run("disasm", &packed, &[])));
    assert_eq!(
        output.lines().collect::<Vec<_>>(),
        [
            "yst00001.ybn\t0x00000020\t11\tWORD\targ0=\"あ\\n\"",
            "yst00001.ybn\t0x00000024\t12\tGO\t#=label(\"done\")",
            "yst00001.ybn\t0x00000028\t13\tLET\tV=[@global[7]]",
            "yst00001.ybn\t0x0000002c\t14\tEND\tlabels=[\"done\"]",
            "yst00002.ybn\t0x00000020\t11\tEND",
        ]
    );
    for input in [&loose, &packed] {
        let subset = success(run(
            "disasm",
            input,
            &[OsStr::new("--script"), OsStr::new("YST00002.YBN")],
        ));
        assert_eq!(subset.trim(), "yst00002.ybn\t0x00000020\t11\tEND");
    }
}

#[test]
fn prints_a_zero_size_branch_as_no_destination() {
    let folder = Temp::new();
    let mut files = members();
    files[3].1 = script(
        &[[4, 2, 0, 0], [3, 0, 0, 0], [3, 0, 0, 0], [3, 0, 0, 0]],
        &[(0, 3, 0), (0, 0, 0x1f)],
        &[0; 0x1f],
    );
    for (name, bytes) in &files {
        fs::write(folder.0.join(name), bytes).unwrap();
    }
    let output = success(run(
        "disasm",
        &folder.0,
        &[OsStr::new("--script"), OsStr::new("yst00001.ybn")],
    ));
    assert_eq!(
        output.lines().next(),
        Some(
            "yst00001.ybn\t0x00000020\t11\tIF\targ0=[\"done\"]@0x0000002c(resource=0x0)\targ0=none(resource=0x1f)"
        )
    );
}

#[test]
fn resolves_folder_variables_in_every_script_of_the_source_folder() {
    let folder = Temp::new();
    let mut files: Vec<(String, Vec<u8>)> = members()
        .into_iter()
        .take(2)
        .map(|(name, bytes)| (name.to_owned(), bytes))
        .collect();
    let mut variables = file(b"YSVR");
    variables.extend([1, 0, 3, 0, 1, 0, 9, 0, 1, 0]);
    variables.extend(0i64.to_le_bytes());
    files.push(("ysv.ybn".to_owned(), variables));
    let mut index = file(b"YSTL");
    index.extend(3u32.to_le_bytes());
    for (id, path) in [(1u32, "a\\one.yst"), (2, "a\\two.yst"), (3, "b\\three.yst")] {
        index.extend(id.to_le_bytes());
        index.extend((path.len() as u32).to_le_bytes());
        index.extend(path.as_bytes());
        index.extend([0; 20]);
        let name = format!("yst{id:05}.ybn");
        let code = script(&[[2, 1, 0, 0]], &[(1, 6, 0)], b"H\x03\0@\x09\0");
        files.push((name, code));
    }
    files.push(("yst_list.ybn".to_owned(), index));
    for (name, bytes) in &files {
        fs::write(folder.0.join(name), bytes).unwrap();
    }
    let output = success(run("disasm", &folder.0, &[]));
    assert_eq!(
        output.lines().collect::<Vec<_>>(),
        [
            "yst00001.ybn\t0x00000020\t11\tLET\tV=[@folder[1:9]]",
            "yst00002.ybn\t0x00000020\t11\tLET\tV=[@folder[1:9]]",
            "yst00003.ybn\t0x00000020\t11\tLET\tV=[@slot[9]]",
        ]
    );
}

#[test]
fn reports_missing_scripts_and_truncated_resources() {
    let folder = Temp::new();
    let mut files = members();
    files[3].1.pop();
    for (name, bytes) in &files {
        fs::write(folder.0.join(name), bytes).unwrap();
    }
    let missing = run(
        "disasm",
        &folder.0,
        &[OsStr::new("--script"), OsStr::new("missing.ybn")],
    );
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no YBN script named"));
    let invalid = run("disasm", &folder.0, &[]);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("truncated YBN"));
}

#[test]
fn runs_the_entry_label_branches_calls_and_returns() {
    let folder = Temp::new();
    let pac = folder.0.join("pac");
    fs::create_dir(&pac).unwrap();
    let mut commands = file(b"YSCM");
    commands.extend(8u32.to_le_bytes());
    commands.extend(0u32.to_le_bytes());
    commands.extend(
        b"WORD\0\x01\0\x03\0GO\0\x01#\0\x02\0GOSUB\0\x01#\0\x02\0RETURN\0\0END\0\0IF\0\0IFEND\0\0FUTURE\0\0",
    );
    let mut labels = file(b"YSLB");
    labels.extend(3u32.to_le_bytes());
    labels.extend([0; 1024]);
    for (name, target, id) in [("SYSTEM_START", 1u32, 1u16), ("main", 3, 1), ("sub", 0, 2)] {
        labels.push(name.len() as u8);
        labels.extend(name.as_bytes());
        labels.extend(0u32.to_le_bytes());
        labels.extend(target.to_le_bytes());
        labels.extend(id.to_le_bytes());
        labels.extend([0, 0]);
    }
    let mut vars = file(b"YSVR");
    vars.extend(0u16.to_le_bytes());
    let main = script(
        &[
            [0, 1, 0, 0],
            [1, 1, 0, 0],
            [7, 0, 0, 0],
            [5, 3, 0, 0],
            [0, 1, 0, 0],
            [6, 0, 0, 0],
            [2, 1, 0, 0],
            [0, 1, 0, 0],
            [4, 0, 0, 0],
        ],
        &[
            (0, 6, 0),
            (3, 9, 6),
            (1, 4, 15),
            (0, 0, 19),
            (0, 5, 19),
            (0, 5, 19),
            (3, 8, 24),
            (0, 5, 32),
        ],
        b"beforeM\x06\0\"main\"B\x01\0\0wrongM\x05\0\"sub\"after",
    );
    let sub = script(&[[0, 1, 0, 0], [3, 0, 0, 0]], &[(0, 6, 0)], b"inside");
    write_archive(
        &pac.join("bn.ypf"),
        &[
            ("ysc.ybn", whole(commands)),
            ("ysl.ybn", labels),
            ("ysv.ybn", vars),
            ("yst00001.ybn", main),
            ("yst00002.ybn", sub),
        ],
    );

    let play = |options: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_yuris"))
            .arg("run")
            .arg(&folder.0)
            .args(options)
            .output()
            .unwrap()
    };
    let result = play(&["--trace"]);
    let trace = String::from_utf8_lossy(&result.stderr);
    assert!(trace.starts_with("yst00001.ybn:0x24\t12\tGO\n"), "{trace}");
    assert!(trace.contains("yst00002.ybn:0x24\t12\tRETURN\n"), "{trace}");
    assert_eq!(success(result), "inside\nafter\n");
    assert_eq!(success(play(&["--max-lines", "1"])), "inside\n");
}

#[test]
fn keeps_writes_to_call_registers_in_the_frame() {
    let folder = Temp::new();
    let pac = folder.0.join("pac");
    fs::create_dir(&pac).unwrap();
    let mut commands = file(b"YSCM");
    commands.extend(5u32.to_le_bytes());
    commands.extend(0u32.to_le_bytes());
    commands.extend(b"WORD\0\x01\0\x03\0LET\0\x02V\0\0\0E\0\0\0IF\0\0IFEND\0\0END\0\0");
    let mut labels = file(b"YSLB");
    labels.extend(1u32.to_le_bytes());
    labels.extend([0; 1024]);
    labels.push(12);
    labels.extend(b"SYSTEM_START");
    labels.extend(0u32.to_le_bytes());
    labels.extend(0u32.to_le_bytes());
    labels.extend([1, 0, 0, 0]);
    let mut vars = file(b"YSVR");
    vars.extend(0u16.to_le_bytes());
    // @PINT(1) is register slot 53 in the 481 layout.
    let register = b"V\x03\0@\x35\0B\x01\0\x01)\x01\0\0".as_slice();
    let mut resources = Vec::new();
    let mut args = Vec::new();
    let mut operand = |id, kind, bytes: &[u8]| {
        args.push((id, kind, bytes.len() as u32, resources.len() as u32));
        resources.extend(bytes);
    };
    operand(0, 1, register);
    operand(1, 1, b"B\x01\0\x07");
    operand(0, 1, &[register, b"B\x01\0\x07=\0\0"].concat());
    operand(0, 0, b"");
    operand(0, 0, b"");
    operand(0, 0, b"seven");
    // The IF's second branch operand points at IFEND, instruction 3.
    args[4].2 = 3;
    let main = script_with_arguments(
        &[
            [1, 2, 0, 0],
            [2, 3, 0, 0],
            [0, 1, 0, 0],
            [3, 0, 0, 0],
            [4, 0, 0, 0],
        ],
        args.into_iter(),
        &resources,
    );
    write_archive(
        &pac.join("bn.ypf"),
        &[
            ("ysc.ybn", whole(commands)),
            ("ysl.ybn", labels),
            ("ysv.ybn", vars),
            ("yst00001.ybn", main),
        ],
    );
    let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .output()
        .unwrap();
    assert_eq!(success(output), "seven\n");
}

#[test]
fn answers_a_mouse_hover_query_with_not_over_into_a_call_register() {
    let folder = Temp::new();
    let pac = folder.0.join("pac");
    fs::create_dir(&pac).unwrap();
    let mut commands = file(b"YSCM");
    commands.extend(5u32.to_le_bytes());
    commands.extend(0u32.to_le_bytes());
    commands.extend(
        b"WORD\0\x01\0\x03\0CGINFO\0\x03ID\0\0\0ONMOUSE\0\0\0LET\0\0\0IF\0\0IFEND\0\0END\0\0",
    );
    let mut labels = file(b"YSLB");
    labels.extend(1u32.to_le_bytes());
    labels.extend([0; 1024]);
    labels.push(12);
    labels.extend(b"SYSTEM_START");
    labels.extend(0u32.to_le_bytes());
    labels.extend(0u32.to_le_bytes());
    labels.extend([1, 0, 0, 0]);
    let mut vars = file(b"YSVR");
    vars.extend(0u16.to_le_bytes());
    // @PINT(1) is register slot 53 in the 481 layout.
    let register = b"V\x03\0@\x35\0B\x01\0\x01)\x01\0\0".as_slice();
    let mut resources = Vec::new();
    let mut args = Vec::new();
    let mut operand = |id, kind, bytes: &[u8]| {
        args.push((id, kind, bytes.len() as u32, resources.len() as u32));
        resources.extend(bytes);
    };
    operand(0, 3, b"M\x03\0\"x\"");
    operand(1, 1, b"B\x01\0\x01");
    operand(2, 1, register);
    operand(0, 1, &[register, b"B\x01\0\x01R\0\0=\0\0"].concat());
    operand(0, 0, b"");
    operand(0, 0, b"");
    operand(0, 0, b"not over");
    // The IF's second branch operand points at IFEND, instruction 3.
    args[5].2 = 3;
    let main = script_with_arguments(
        &[
            [1, 3, 0, 0],
            [2, 3, 0, 0],
            [0, 1, 0, 0],
            [3, 0, 0, 0],
            [4, 0, 0, 0],
        ],
        args.into_iter(),
        &resources,
    );
    write_archive(
        &pac.join("bn.ypf"),
        &[
            ("ysc.ybn", whole(commands)),
            ("ysl.ybn", labels),
            ("ysv.ybn", vars),
            ("yst00001.ybn", main),
        ],
    );
    let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .output()
        .unwrap();
    assert_eq!(success(output), "not over\n");
}

/// A bundle whose entry runs `LOOP count` around `body`, then `END`.
fn loop_bundle(folder: &Path, count: Option<u8>, body: Option<&[u8]>) {
    let pac = folder.join("pac");
    fs::create_dir(&pac).unwrap();
    let mut commands = file(b"YSCM");
    commands.extend(4u32.to_le_bytes());
    commands.extend(0u32.to_le_bytes());
    commands.extend(b"WORD\0\x01\0\x03\0LOOP\0\0LOOPEND\0\0END\0\0");
    let mut labels = file(b"YSLB");
    labels.extend(1u32.to_le_bytes());
    labels.extend([0; 1024]);
    labels.push(12);
    labels.extend(b"SYSTEM_START");
    labels.extend(0u32.to_le_bytes());
    labels.extend(0u32.to_le_bytes());
    labels.extend([1, 0, 0, 0]);
    let mut vars = file(b"YSVR");
    vars.extend(0u16.to_le_bytes());
    // The branch operand names the LOOPEND instruction.
    let end = 1 + u32::from(body.is_some());
    let mut code = vec![[1, 1 + u8::from(count.is_some()), 0, 0]];
    let mut args = Vec::new();
    let mut resources = Vec::new();
    if let Some(count) = count {
        args.push((0, 1, 4, 0));
        resources.extend([b'B', 1, 0, count]);
    }
    args.push((0, 0, end, 0));
    if let Some(body) = body {
        code.push([0, 1, 0, 0]);
        args.push((0, 0, body.len() as u32, resources.len() as u32));
        resources.extend(body);
    }
    code.extend([[2, 0, 0, 0], [3, 0, 0, 0]]);
    let main = script_with_arguments(&code, args.into_iter(), &resources);
    write_archive(
        &pac.join("bn.ypf"),
        &[
            ("ysc.ybn", whole(commands)),
            ("ysl.ybn", labels),
            ("ysv.ybn", vars),
            ("yst00001.ybn", main),
        ],
    );
}

#[test]
fn restarts_the_idle_bound_at_each_dialogue_record() {
    let folder = Temp::new();
    loop_bundle(&folder.0, Some(5), Some(b"x"));
    let play = |limit: &str| {
        Command::new(env!("CARGO_BIN_EXE_yuris"))
            .arg("run")
            .arg(&folder.0)
            .args(["--idle-limit", limit])
            .output()
            .unwrap()
    };
    // Twelve instructions in all, never more than three between lines.
    assert_eq!(success(play("3")), "x\nx\nx\nx\nx\n");

    let stuck = Temp::new();
    loop_bundle(&stuck.0, None, None);
    let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&stuck.0)
        .args(["--idle-limit", "50"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains(
            "ran 50 instructions without dialogue or a choice \
             (no recognised title menu, story choice or click wait labels)"
        ),
        "{error}"
    );
}

#[test]
fn reports_normal_run_stops_on_stderr() {
    let folder = Temp::new();
    loop_bundle(&folder.0, Some(2), Some(b"x"));
    for (options, reason) in [
        (&[][..], "stopped: END"),
        (&["--max-lines", "1"][..], "stopped: line limit"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
            .arg("run")
            .arg(&folder.0)
            .args(options)
            .output()
            .unwrap();
        assert!(output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(reason), "{stderr}");
    }
}

#[test]
fn names_the_last_instruction_when_a_script_falls_off_its_end() {
    let folder = Temp::new();
    let pac = folder.0.join("pac");
    fs::create_dir(&pac).unwrap();
    let mut commands = file(b"YSCM");
    commands.extend(1u32.to_le_bytes());
    commands.extend(0u32.to_le_bytes());
    commands.extend(b"WORD\0\x01\0\x03\0");
    let mut labels = file(b"YSLB");
    labels.extend(1u32.to_le_bytes());
    labels.extend([0; 1024]);
    labels.push(12);
    labels.extend(b"SYSTEM_START");
    labels.extend(0u32.to_le_bytes());
    labels.extend(0u32.to_le_bytes());
    labels.extend([1, 0, 0, 0]);
    let mut vars = file(b"YSVR");
    vars.extend(0u16.to_le_bytes());
    let main = script(&[[0, 1, 0, 0]], &[(0, 4, 0)], b"last");
    write_archive(
        &pac.join("bn.ypf"),
        &[
            ("ysc.ybn", whole(commands)),
            ("ysl.ybn", labels),
            ("ysv.ybn", vars),
            ("yst00001.ybn", main),
        ],
    );
    let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "last\n");
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("yst00001.ybn:0x20 WORD: invalid fallthrough at end of script"),
        "{error}"
    );
}

#[test]
fn refuses_another_build_that_shares_the_version_number() {
    // A version 500 with the 121 commands of 555 has been reported.
    for (version, known, other) in [
        (247u32, 85u32, 84u32),
        (290, 93, 94),
        (481, 119, 105),
        (500, 99, 121),
        (555, 121, 99),
    ] {
        let folder = Temp::new();
        loop_bundle(&folder.0, None, Some(b"x"));
        let mut members = bundle(version, 0, b"", &[("SYSTEM_START", 0)], &[0, 0], Vec::new());
        members[0].1.truncate(16);
        members[0].1[8..12].copy_from_slice(&other.to_le_bytes());
        for _ in 0..other {
            members[0].1.extend(b"UNUSED\0\0");
        }
        write_archive(&folder.0.join("pac/bn.ypf"), &members);
        let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
            .arg("run")
            .arg(&folder.0)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        let wanted = format!(
            "unsupported build of version {version}: its command table has {other} entries, the supported one has {known}"
        );
        assert!(error.contains(&wanted), "{error}");
        // The tables and scripts of such a build can still be read.
        let table = folder.0.join("ysc.ybn");
        fs::write(&table, &members[0].1).unwrap();
        assert!(success(run("info", &table, &[])).contains(&format!("version\t{version}")));
    }
}

#[test]
fn submits_terminal_and_replayed_choices_to_the_script_callback() {
    let folder = Temp::new();
    let pac = folder.0.join("pac");
    fs::create_dir(&pac).unwrap();
    let mut commands = file(b"YSCM");
    commands.extend([9, 0, 0, 0, 0, 0, 0, 0]);
    commands.extend(
        b"WORD\0\x01\0\x03\0GOSUB\0\x03#\0\x02\0PSTR\0\x03\0PSTR2\0\x03\0WAIT\0\0END\0\0RETURN\0\0IF\0\0IFBLEND\0\0ELSE\0\0IFEND\0\0",
    );
    let mut labels = file(b"YSLB");
    labels.extend(3u32.to_le_bytes());
    labels.extend([0; 1024]);
    for (name, target) in [
        ("SYSTEM_START", 0u32),
        ("ES.SEL.SET", 3),
        ("ES.SEL.BTN.SEL.ON", 4),
    ] {
        labels.push(name.len() as u8);
        labels.extend(name.as_bytes());
        labels.extend(0u32.to_le_bytes());
        labels.extend(target.to_le_bytes());
        labels.extend([1, 0, 0, 0]);
    }
    let mut vars = file(b"YSVR");
    vars.extend(0u16.to_le_bytes());
    let mut resources = Vec::new();
    let mut args = Vec::new();
    let mut operand = |id, kind, bytes: &[u8]| {
        args.push((id, kind, bytes.len() as u32, resources.len() as u32));
        resources.extend(bytes);
    };
    operand(0, 3, b"M\x0c\0\"ES.SEL.SET\"");
    operand(1, 3, b"M\x06\0\"Left\"");
    operand(2, 3, b"M\x07\0\"Right\"");
    operand(0, 1, b"V\x03\0@\x35\0B\x01\0\x01)\x01\0\0B\x01\0\x01=\0\0");
    args.extend([(0, 0, 7, 0), (0, 0, 9, 0)]);
    for word in [b"left".as_slice(), b"right"] {
        args.push((0, 0, word.len() as u32, resources.len() as u32));
        resources.extend(word);
    }
    let main = script_with_arguments(
        &[
            [1, 3, 0, 0],
            [2, 0, 0, 0],
            [3, 0, 0, 0],
            [4, 0, 0, 0],
            [5, 3, 0, 0],
            [0, 1, 0, 0],
            [6, 0, 0, 0],
            [7, 0, 0, 0],
            [0, 1, 0, 0],
            [8, 0, 0, 0],
            [4, 0, 0, 0],
        ],
        args.into_iter(),
        &resources,
    );
    write_archive(
        &pac.join("bn.ypf"),
        &[
            ("ysc.ybn", whole(commands)),
            ("ysl.ybn", labels),
            ("ysv.ybn", vars),
            ("yst00001.ybn", main),
        ],
    );
    let play = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_yuris"));
        command.arg("run").arg(&folder.0);
        command
    };
    let mut interactive = play()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    interactive
        .stdin
        .take()
        .unwrap()
        .write_all(b"0\n2\n")
        .unwrap();
    let result = interactive.wait_with_output().unwrap();
    let prompts = String::from_utf8_lossy(&result.stderr);
    assert!(prompts.contains("  1. Left\n  2. Right\n"));
    assert_eq!(success(result), "right\n");
    assert_eq!(
        success(play().args(["--choices", "1"]).output().unwrap()),
        "left\n"
    );
    let unanswered = play().stdin(Stdio::null()).output().unwrap();
    assert!(String::from_utf8_lossy(&unanswered.stderr).contains("stopped: choice"));
    assert_eq!(success(unanswered), "");
    let scanned = play().arg("--scan").stdin(Stdio::null()).output().unwrap();
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(scanned.status.success(), "{stderr}");
    assert!(scanned.stdout.is_empty());
    assert!(stderr.contains("1 dialogue records, 1 choices"), "{stderr}");
    assert!(stderr.contains("stopped: END"), "{stderr}");
}

#[test]
fn selects_a_legacy_option_through_alpha_hit_and_the_left_button() {
    let folder = Temp::new();
    let table = b"GOSUB\0\x03#\0\x02\0PSTR\0\x03\0PSTR2\0\x03\0INT\0\x02SET\0\0\0SET\0\0\0CGINFO\0\x04ID\0\0\0ONMOUSE2\0\0\0NO\0\0\0LET\0\0\0IF\0\0WORD\0\x01\0\x03\0IFEND\0\0END\0\0RETURN\0\0";
    let code = [
        [0, 3],
        [1, 2],
        [2, 4],
        [3, 3],
        [4, 1],
        [5, 0],
        [6, 0],
        [7, 0],
    ];
    let mut args = Vec::new();
    let mut data = Vec::new();
    let mut operand = |id, kind, value: &[u8]| {
        args.push((id, kind, value.len() as u32, data.len() as u32));
        data.extend(value);
    };
    let variable = b"H\x03\0@\xe8\x03";
    operand(0, 3, b"M\x0c\0\"es.SEL.SET\"");
    operand(1, 3, b"M\x06\0\"Left\"");
    operand(2, 3, b"M\x07\0\"Right\"");
    operand(0, 1, variable);
    operand(1, 1, b"B\x01\0\0");
    operand(0, 3, b"M\x08\0\"SEL.CG\"");
    operand(1, 1, b"B\x01\0\x01");
    operand(2, 1, b"B\x01\0\x02");
    operand(3, 1, variable);
    operand(
        0,
        1,
        b"H\x03\0@\xe8\x03B\x01\0\0>\0\0H\x03\0@\x52\0B\x01\0\x01=\0\0&\0\0",
    );
    operand(0, 0, b"");
    operand(0, 0, b"");
    operand(0, 0, b"clicked");
    let (_, positions) = inline_script(290, &code, args.iter().copied(), &data);
    args[11].2 = positions[5];
    let (script, _) = inline_script(290, &code, args, &data);
    run_bundle(
        &folder.0,
        290,
        8,
        table,
        &[("SYSTEM_START", 0), ("es.SEL.SET", positions[7])],
        &[0, 0],
        script,
    );
    let result = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .args(["--choices", "2"])
        .output()
        .unwrap();
    assert_eq!(success(result), "clicked\n");
}

#[test]
fn continues_a_cut_in_that_waits_for_the_second_input_mode() {
    let folder = Temp::new();
    let table = b"GOSUB\0\x02#\0\x02\0PINT\0\0\0END\0\0LOOP\0\0WAIT\0\0LOOPEND\0\0RETURN\0\0WORD\0\x01\0\x03\0";
    let data = b"M\x0d\0\"ES.CSEL.SET\"B\x01\0\x02continued";
    let script = script_with_arguments(
        &[
            [0, 2, 0, 0],
            [1, 0, 0, 0],
            [2, 1, 0, 0],
            [3, 0, 0, 0],
            [4, 0, 0, 0],
            [5, 0, 0, 0],
            [6, 1, 0, 0],
            [1, 0, 0, 0],
        ],
        [(0, 3, 16, 0), (1, 1, 4, 16), (0, 0, 4, 0), (0, 0, 9, 20)].into_iter(),
        data,
    );
    run_bundle(
        &folder.0,
        481,
        7,
        table,
        &[
            ("SYSTEM_START", 0),
            ("ES.CSEL.SET", 2),
            ("ES.CSEL.BTN.SEL.ON", 6),
        ],
        &[0, 0],
        script,
    );
    let result = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .args(["--idle-limit", "30"])
        .output()
        .unwrap();
    assert_eq!(success(result), "continued\n");
}

#[test]
fn selects_an_existing_legacy_graphical_button_by_its_original_number() {
    let folder = Temp::new();
    let table = b"GOSUB\0\x01#\0\x02\0INT\0\x02SET\0\0\0SET\0\0\0CG\0\x03ID\0\0\0NO\0\0\0RID\0\0\0CGINFO\0\x04ID\0\0\0ONMOUSE\0\0\0NO\0\0\0LET\0\0\0IF\0\0WORD\0\x01\0\x03\0IFEND\0\0END\0\0RETURN\0\0";
    let code = [
        [0, 1],
        [1, 2],
        [2, 3],
        [3, 4],
        [4, 3],
        [5, 1],
        [6, 0],
        [7, 0],
        [8, 0],
    ];
    let mut args = Vec::new();
    let mut data = Vec::new();
    let mut operand = |id, kind, value: &[u8]| {
        args.push((id, kind, value.len() as u32, data.len() as u32));
        data.extend(value);
    };
    let variable = b"H\x03\0@\xe8\x03";
    let layer = b"M\x0e\0\"SEL4.BTN.OFF\"";
    let two = b"B\x01\0\x02";
    operand(0, 3, b"M\x0d\0\"es.SEL4.SET\"");
    operand(0, 1, variable);
    operand(1, 1, b"B\x01\0\0");
    operand(0, 3, layer);
    operand(1, 1, two);
    operand(2, 1, two);
    operand(0, 3, layer);
    operand(1, 1, b"B\x01\0\x01");
    operand(2, 1, two);
    operand(3, 1, variable);
    operand(
        0,
        1,
        b"H\x03\0@\xe8\x03B\x01\0\0=\0\0H\x03\0@\x52\0B\x01\0\x01=\0\0&\0\0",
    );
    operand(0, 0, b"");
    operand(0, 0, b"");
    operand(0, 0, b"clicked");
    let (_, positions) = inline_script(290, &code, args.iter().copied(), &data);
    args[12].2 = positions[6];
    let (script, _) = inline_script(290, &code, args, &data);
    run_bundle(
        &folder.0,
        290,
        9,
        table,
        &[("SYSTEM_START", 0), ("es.SEL4.SET", positions[8])],
        &[0, 0],
        script,
    );
    let result = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .args(["--choices", "1"])
        .output()
        .unwrap();
    assert_eq!(success(result), "clicked\n");
}

#[test]
fn word_buffers_are_visible_to_the_renderer_before_the_producer_resumes() {
    let folder = Temp::new();
    let table = b"TASK\0\x02ID\0\x01\0#\0\x02\0WORD\0\x01\0\x03\0RETURNCODE\0\0IF\0\0IFEND\0\0END\0\0TASKEND\0\0";
    let code = [
        [0, 2],
        [1, 1],
        [1, 1],
        [2, 0],
        [3, 3],
        [1, 1],
        [4, 0],
        [5, 0],
        [3, 3],
        [1, 1],
        [4, 0],
        [6, 0],
    ];
    let mut data = Vec::new();
    let mut args = Vec::new();
    let mut operand = |id, kind, value: &[u8]| {
        args.push((id, kind, value.len() as u32, data.len() as u32));
        data.extend(value);
    };
    operand(0, 3, b"M\x08\0\"render\"");
    operand(1, 3, b"M\x08\0\"RENDER\"");
    operand(0, 0, b"a");
    operand(0, 0, b"\x82\xa0");
    operand(0, 1, b"H\x03\0$\x3a\0M\x02\0\"\"=\0\0");
    operand(0, 0, b"");
    operand(0, 0, b"");
    operand(0, 0, b"cleared");
    operand(
        0,
        1,
        b"H\x03\0$\x3a\0M\x08\0\"12CRPE\"=\0\0H\x03\0$\x39\0M\x05\0\"a\x82\xa0\"=\0\0&\0\0",
    );
    operand(0, 0, b"");
    operand(0, 0, b"");
    operand(0, 0, b"rendered");
    let (_, positions) = inline_script(247, &code, args.iter().copied(), &data);
    args[6].2 = positions[6];
    args[10].2 = positions[10];
    let (script, _) = inline_script(247, &code, args, &data);
    run_bundle(
        &folder.0,
        247,
        7,
        table,
        &[("SYSTEM_START", 0), ("RENDER", positions[8])],
        &[0, 0],
        script,
    );
    let result = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .output()
        .unwrap();
    assert_eq!(success(result), "a\nあ\nrendered\ncleared\n");
}

/// Prints `a`, runs `TEXT CLEAR=1` (with a `LET` result when `result`
/// is set), then prints `cleared` only if `$57` reads empty.
fn text_clear(result: bool) -> std::process::Output {
    let folder = Temp::new();
    let table = b"WORD\0\x01\0\x03\0TEXT\0\x02CLEAR\0\0\0LET\0\0\0IF\0\0IFEND\0\0END\0\0";
    let code = [
        [0, 1],
        [1, 1 + u8::from(result)],
        [2, 3],
        [0, 1],
        [3, 0],
        [4, 0],
    ];
    let mut data = Vec::new();
    let mut args = Vec::new();
    let mut operand = |id, kind, value: &[u8]| {
        args.push((id, kind, value.len() as u32, data.len() as u32));
        data.extend(value);
    };
    operand(0, 0, b"a");
    operand(0, 1, b"B\x01\0\x01");
    if result {
        operand(1, 1, b"H\x03\0@\0\0");
    }
    operand(0, 1, b"H\x03\0$\x39\0M\x02\0\"\"=\0\0");
    operand(0, 0, b"");
    operand(0, 0, b"");
    operand(0, 0, b"cleared");
    let end = args.len() - 2;
    let (_, positions) = inline_script(247, &code, args.iter().copied(), &data);
    args[end].2 = positions[4];
    let (script, _) = inline_script(247, &code, args, &data);
    run_bundle(
        &folder.0,
        247,
        5,
        table,
        &[("SYSTEM_START", 0)],
        &[0, 0],
        script,
    );
    Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .output()
        .unwrap()
}

#[test]
fn reports_a_32_bit_display_in_the_colour_depth_slot() {
    let folder = Temp::new();
    let table = b"WORD\0\x01\0\x03\0IF\0\0IFEND\0\0END\0\0";
    let code = [[1, 3], [0, 1], [2, 0], [3, 0]];
    let mut data = Vec::new();
    let mut args = Vec::new();
    let mut operand = |id, kind, value: &[u8]| {
        args.push((id, kind, value.len() as u32, data.len() as u32));
        data.extend(value);
    };
    operand(0, 1, b"H\x03\0@\x34\0B\x01\0\x20=\0\0");
    operand(0, 0, b"");
    operand(0, 0, b"");
    operand(0, 0, b"32-bit");
    let (_, positions) = inline_script(247, &code, args.iter().copied(), &data);
    args[2].2 = positions[2];
    let (script, _) = inline_script(247, &code, args, &data);
    run_bundle(
        &folder.0,
        247,
        4,
        table,
        &[("SYSTEM_START", 0)],
        &[0, 0],
        script,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .output()
        .unwrap();
    assert_eq!(success(output), "32-bit\n");
}

#[test]
fn a_247_text_clear_keeps_an_unarmed_word_stream() {
    // Four-leaf 0x430998 checks text-object +0x2f before clearing.
    assert_eq!(success(text_clear(false)), "a\n");
}

#[test]
fn text_clear_still_refuses_a_result_it_cannot_produce() {
    let output = text_clear(true);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("TEXT: unsupported command or operands"),
        "{stderr}"
    );
}

/// Runs a legacy text menu whose `es.SEL.A` label sits at instruction
/// `setter`. At 10 it is the flag LET; at 13 it is a bare RETURN.
fn legacy_choice(setter: usize) -> std::process::Output {
    let folder = Temp::new();
    let table = b"GOSUB\0\x05#\0\x02\0PSTR\0\x03\0PSTR2\0\x03\0PINT\0\0\0PINT2\0\0\0LET\0\x02SET\0\0\0SET\0\0\0CGINFO\0\x04ID\0\0\0ONMOUSE\0\0\0NO\0\0\0LET\0\0\0IF\0\0WORD\0\x01\0\x03\0IFEND\0\0END\0\0RETURN\0\0LOOP\0\0LOOPEND\0\0";
    let code = [
        [0, 3],
        [1, 2],
        [1, 2],
        [0, 3],
        [2, 4],
        [3, 3],
        [4, 1],
        [5, 0],
        [6, 0],
        [7, 0],
        [8, 2],
        [1, 2],
        [9, 0],
        [7, 0],
    ];
    let mut data = Vec::new();
    let mut args = Vec::new();
    let mut operand = |id, kind, value: &[u8]| {
        args.push((id, kind, value.len() as u32, data.len() as u32));
        data.extend(value);
    };
    let zero = b"B\x01\0\0";
    let one = b"B\x01\0\x01";
    let flag = b"V\x03\0@\xe9\x03B\x01\0\x01)\x01\0\0";
    let other = b"V\x03\0@\xe9\x03B\x01\0\x02)\x01\0\0";
    let hover = b"V\x03\0@\xe9\x03B\x01\0\0)\x01\0\0";
    operand(0, 3, b"M\x0a\0\"es.SEL.A\"");
    operand(3, 1, zero);
    operand(4, 1, one);
    operand(0, 1, flag);
    operand(1, 1, zero);
    operand(0, 1, other);
    operand(1, 1, one);
    operand(0, 3, b"M\x0c\0\"es.SEL.SET\"");
    operand(1, 3, b"M\x06\0\"Left\"");
    operand(2, 3, b"M\x07\0\"Right\"");
    operand(0, 3, b"M\x08\0\"SEL.CG\"");
    operand(1, 1, one);
    operand(2, 1, one);
    operand(3, 1, hover);
    operand(0, 1, &[hover.as_slice(), b"B\x01\0\0=\0\0"].concat());
    operand(0, 0, b"");
    operand(0, 0, b"");
    operand(0, 0, b"enabled");
    operand(0, 1, one);
    operand(0, 0, b"");
    operand(0, 1, b"V\x03\0@\xe9\x03H\x03\0@\x20\0)\x01\0\0");
    operand(
        1,
        1,
        b"B\x01\0\x01V\x03\0@\x22\0H\x03\0@\x20\0)\x01\0\0-\0\0",
    );
    let (_, positions) = inline_script(290, &code, args.iter().copied(), &data);
    args[16].2 = positions[7];
    args[19].2 = positions[12];
    let (script, _) = inline_script(290, &code, args, &data);
    let mut variables = vec![1, 0, 1, 0, 0, 0xe9, 3, 1, 1];
    variables.extend(3u32.to_le_bytes());
    variables.extend(0i64.to_le_bytes());
    run_bundle(
        &folder.0,
        290,
        10,
        table,
        &[
            ("SYSTEM_START", 0),
            ("es.SEL.SET", positions[9]),
            ("es.SEL.A", positions[setter]),
        ],
        &variables,
        script,
    );
    Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .args(["--choices", "1"])
        .output()
        .unwrap()
}

#[test]
fn legacy_choices_omit_an_option_the_script_disables_after_setup() {
    let output = legacy_choice(10);
    let prompt = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(prompt.contains("  1. Left"), "{prompt}");
    assert!(!prompt.contains("Right"), "{prompt}");
    assert_eq!(success(output), "enabled\n");
}

#[test]
fn refuses_a_legacy_menu_whose_enable_flags_it_cannot_read() {
    let output = legacy_choice(13);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("unsupported es.SEL.A enable flags in an unrecognised form"),
        "{stderr}"
    );
}

#[test]
fn key_counters_count_released_rounds_without_a_window() {
    let folder = Temp::new();
    let table = b"IF\0\0WORD\0\x01\0\x03\0IFEND\0\0LET\0\x01\0\0\0END\0\0";
    let control: &[u8] = b"H\x03\0@\xf7\0";
    let cell = |index: u8| [b"V\x03\0@\x90\0B\x01\0".as_slice(), &[index], b")\x01\0\0"].concat();
    let released = |value: &[u8]| [value, b"B\x01\0\x01R\0\0=\0\0"].concat();
    let zero = |value: &[u8]| [value, b"B\x01\0\0=\0\0"].concat();
    let checks = [
        (released(control), "control"),
        (released(b"H\x03\0@\x93\0"), "left"),
        (released(&cell(17)), "cell"),
        (released(&cell(1)), "left cell"),
        (zero(&cell(0)), "no key"),
        (released(b"H\x03\0@\x11\x01"), "last"),
        (zero(control), "written"),
    ];
    let mut code = Vec::new();
    let mut args: Vec<(u16, u8, u32, u32)> = Vec::new();
    let mut data = Vec::new();
    for (index, (condition, word)) in checks.iter().enumerate() {
        let mut operand = |kind, bytes: &[u8], target: Option<u32>| {
            let size = target.unwrap_or(bytes.len() as u32);
            args.push((0, kind, size, data.len() as u32));
            data.extend(bytes);
        };
        if index + 1 == checks.len() {
            // A script cannot hold a released key down.
            operand(1, control, None);
            operand(1, b"B\x01\0\x05", None);
            code.push([3, 2, 0, 0]);
        }
        let end = code.len() as u32 + 2;
        operand(1, condition, None);
        operand(0, b"", Some(0));
        operand(0, b"", Some(end));
        operand(0, word.as_bytes(), None);
        code.extend([[0, 3, 0, 0], [1, 1, 0, 0], [2, 0, 0, 0]]);
    }
    code.push([4, 0, 0, 0]);
    let script = script_with_arguments(&code, args.into_iter(), &data);
    run_bundle(
        &folder.0,
        481,
        5,
        table,
        &[("SYSTEM_START", 0)],
        &[0, 0],
        script,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .output()
        .unwrap();
    assert_eq!(
        success(output),
        "control\nleft\ncell\nleft cell\nno key\nlast\nwritten\n"
    );
}

#[test]
fn click_wait_sees_one_press_and_a_release_without_periodic_presses() {
    let folder = Temp::new();
    let table = b"WAIT\0\0IF\0\0WORD\0\x01\0\x03\0IFEND\0\0GOSUB\0\x01#\0\x02\0END\0\0LOOP\0\0LOOPEND\0\0RETURN\0\0";
    let mut args = Vec::new();
    let mut data = Vec::new();
    let mut operand = |kind, size, bytes: &[u8]| {
        args.push((0, kind, size, data.len() as u32));
        data.extend(bytes);
    };
    let pressed = b"H\x03\0@\x93\0B\x01\0\x01=\0\0";
    let released = b"H\x03\0@\x93\0B\x01\0\x01R\0\0=\0\0";
    operand(1, pressed.len() as u32, pressed);
    operand(0, 0, b"");
    operand(0, 3, b"");
    operand(0, 5, b"stray");
    operand(3, 17, b"M\x0e\0\"es.CLICKWAIT\"");
    operand(1, released.len() as u32, released);
    operand(0, 0, b"");
    operand(0, 7, b"");
    operand(0, 8, b"released");
    operand(1, 4, b"B\x01\0\x02");
    operand(0, 14, b"");
    operand(1, pressed.len() as u32, pressed);
    operand(0, 0, b"");
    operand(0, 12, b"");
    operand(0, 7, b"pressed");
    let script = script_with_arguments(
        &[
            [0, 0, 0, 0],
            [1, 3, 0, 0],
            [2, 1, 0, 0],
            [3, 0, 0, 0],
            [4, 1, 0, 0],
            [1, 3, 0, 0],
            [2, 1, 0, 0],
            [3, 0, 0, 0],
            [5, 0, 0, 0],
            [6, 2, 0, 0],
            [1, 3, 0, 0],
            [2, 1, 0, 0],
            [3, 0, 0, 0],
            [0, 0, 0, 0],
            [7, 0, 0, 0],
            [8, 0, 0, 0],
        ],
        args.into_iter(),
        &data,
    );
    run_bundle(
        &folder.0,
        481,
        9,
        table,
        &[("SYSTEM_START", 0), ("es.CLICKWAIT", 9)],
        &[0, 0],
        script,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .output()
        .unwrap();
    assert_eq!(success(output), "pressed\nreleased\n");
}

/// A 64x48 window in the version 247 configuration layout.
fn config_247() -> Vec<u8> {
    let mut config = b"YSCF".to_vec();
    config.extend(247u32.to_le_bytes());
    config.resize(20, 0);
    config.extend(64u32.to_le_bytes());
    config.extend(48u32.to_le_bytes());
    config.resize(48, 0);
    config.extend([0, 0]);
    config
}

/// A 17x11 window in the version 290 configuration layout.
fn config_290() -> Vec<u8> {
    let mut config = b"YSCF".to_vec();
    config.extend(290u32.to_le_bytes());
    config.resize(16, 0);
    config.extend(17u32.to_le_bytes());
    config.extend(11u32.to_le_bytes());
    config.resize(66, 0);
    config
}

#[test]
fn render_247_draws_the_full_opaque_extent_of_a_sized_empty_cg() {
    use yuris_host::{decode, save_png, surface};

    let folder = Temp::new();
    let table = b"CG\0\x05ID\0\x01\0FILE\0\x03\0SX\0\0\0SY\0\0\0Z\0\0\0WORD\0\x01\0\x03\0WAIT\0\x01FRAME\0\0\0LOOPEND\0\0END\0\0";
    let code = [[0, 2], [0, 5], [1, 1], [2, 1], [3, 0], [4, 0]];
    let mut data = Vec::new();
    let args = [
        (0, 3, b"M\x06\0\"base\"".as_slice()),
        (1, 3, b"M\x0a\0\"base.png\""),
        (0, 3, b"M\x05\0\"box\""),
        (1, 3, b"M\x02\0\"\""),
        (2, 1, b"B\x01\0\x03"),
        (3, 1, b"B\x01\0\x02"),
        (4, 1, b"B\x01\0\x01"),
        (0, 0, b"line"),
        (0, 1, b"B\x01\0\x01"),
    ]
    .map(|(id, kind, bytes)| {
        let descriptor = (id, kind, bytes.len() as u32, data.len() as u32);
        data.extend(bytes);
        descriptor
    });
    let (script, positions) = inline_script(247, &code, args, &data);
    let mut members = bundle(
        247,
        5,
        table,
        &[("SYSTEM_START", 0), ("es.CLICKWAIT", positions[3])],
        &[0, 0],
        script,
    );
    members.push(("yscfg.ybn", config_247()));
    let pac = folder.0.join("pac");
    fs::create_dir(&pac).unwrap();
    write_archive(&pac.join("bn.ypf"), &members);
    let red = [192, 24, 48, 255];
    save_png(&folder.0.join("base.png"), &surface(6, 5, red).unwrap()).unwrap();

    let capture = |target: &str| {
        let out = folder.0.join("frame.png");
        let result = Command::new(env!("CARGO_BIN_EXE_yuris"))
            .arg("render")
            .arg(&folder.0)
            .args(["--at", target, "--out"])
            .arg(&out)
            .output()
            .unwrap();
        if target == "frame:1" {
            assert!(String::from_utf8_lossy(&result.stderr).contains("frame 1 at 0 virtual ms"));
        }
        success(result);
        decode(&fs::read(out).unwrap()).unwrap()
    };
    let frame = capture("line:1");
    assert_eq!(capture("frame:1"), frame);
    assert_eq!(frame.get_pixel(0, 0).0, [0, 0, 0, 255]);
    assert_eq!(frame.get_pixel(2, 1).0, [0, 0, 0, 255]);
    assert_eq!(frame.get_pixel(3, 1).0, red);
    assert_eq!(frame.get_pixel(2, 2).0, red);
}

#[test]
fn render_481_crossfades_into_the_entire_script_sized_bitmap() {
    use yuris_host::{decode, save_png, surface};

    let folder = Temp::new();
    let table = b"CG\0\x05ID\0\x01\0FILE\0\x03\0SX\0\0\0SY\0\0\0E\0\0\0CGACT\0\x05ID\0\x01\0ID2\0\x01\0ID3\0\x01\0TRANSITION\0\0\0SET\0\0\0WAIT\0\x01FRAME\0\0\0END\0\0";
    let code = [
        [0, 3, 0, 0],
        [0, 3, 0, 0],
        [0, 4, 0, 0],
        [1, 5, 0, 0],
        [2, 1, 0, 0],
        [3, 0, 0, 0],
    ];
    let mut data = Vec::new();
    let zero = b"B\x01\0\x00".as_slice();
    let args = [
        (0, 3, b"M\x03\0\"a\"".as_slice()),
        (1, 3, b"M\x07\0\"a.png\""),
        (4, 1, zero),
        (0, 3, b"M\x03\0\"b\""),
        (1, 3, b"M\x07\0\"b.png\""),
        (4, 1, zero),
        (0, 3, b"M\x05\0\"dst\""),
        (1, 3, b"M\x02\0\"\""),
        (2, 1, b"B\x01\0\x03"),
        (3, 1, b"B\x01\0\x02"),
        (0, 3, b"M\x03\0\"a\""),
        (1, 3, b"M\x03\0\"b\""),
        (2, 3, b"M\x05\0\"dst\""),
        (3, 1, zero),
        (4, 1, b"B\x01\0\x7f"),
        (0, 1, b"B\x01\0\x01"),
    ]
    .map(|(id, kind, bytes)| {
        let descriptor = (id, kind, bytes.len() as u32, data.len() as u32);
        data.extend(bytes);
        descriptor
    });
    let script = script_with_arguments(&code, args.into_iter(), &data);
    let mut members = bundle(481, 4, table, &[("SYSTEM_START", 0)], &[0, 0], script);
    let mut config = file(b"YSCF");
    config.resize(16, 0);
    config.extend(64u32.to_le_bytes());
    config.extend(48u32.to_le_bytes());
    config.resize(78, 0);
    members.push(("yscfg.ybn", config));
    let pac = folder.0.join("pac");
    fs::create_dir(&pac).unwrap();
    write_archive(&pac.join("bn.ypf"), &members);
    save_png(
        &folder.0.join("a.png"),
        &surface(3, 2, [200, 0, 140, 255]).unwrap(),
    )
    .unwrap();
    save_png(
        &folder.0.join("b.png"),
        &surface(3, 2, [0, 100, 60, 255]).unwrap(),
    )
    .unwrap();

    let out = folder.0.join("frame.png");
    success(
        Command::new(env!("CARGO_BIN_EXE_yuris"))
            .arg("render")
            .arg(&folder.0)
            .args(["--at", "frame:1", "--out"])
            .arg(&out)
            .output()
            .unwrap(),
    );
    let pixels = decode(&fs::read(out).unwrap()).unwrap();
    assert_eq!(pixels.get_pixel(0, 0).0, [100, 50, 100, 255]);
    assert_eq!(pixels.get_pixel(2, 1).0, [100, 50, 100, 255]);
    assert_eq!(pixels.get_pixel(3, 1).0, [0, 0, 0, 255]);
}

#[test]
fn canvas_commands_change_the_size_that_windowinfo_reports() {
    let folder = Temp::new();
    let table = b"WINDOW\0\x03NO\0\0\0SX\0\0\0SY\0\0\0SYSTEM\0\x01SY\0\0\0WINDOWINFO\0\x04NO\0\0\0SX\0\0\0SY\0\0\0LET\0\0\0IF\0\0IFEND\0\0WORD\0\x01\0\x03\0WAIT\0\x01FRAME\0\0\0END\0\0";
    // @PINT(1) is register slot 53 in the 481 layout.
    let register = b"V\x03\0@\x35\0B\x01\0\x01)\x01\0\0".as_slice();
    let equal = |value| [register, &[b'B', 1, 0, value], b"=\0\0"].concat();
    let (wide, tall) = (equal(70), equal(50));
    let number = |value: &'static [u8; 4]| value.as_slice();
    let zero = number(b"B\x01\0\x00");
    let one = number(b"B\x01\0\x01");
    let mut data = Vec::new();
    let mut args = [
        (0, 1, zero),
        (1, 1, number(b"B\x01\0\x46")),
        (0, 1, number(b"B\x01\0\x32")),
        (0, 1, zero),
        (1, 1, one),
        (3, 1, register),
        (0, 1, &wide),
        (0, 0, b""),
        (0, 0, b""),
        (0, 0, b"wide"),
        (0, 1, zero),
        (1, 1, number(b"B\x01\0\x50")),
        (0, 1, zero),
        (2, 1, one),
        (3, 1, register),
        (0, 1, &tall),
        (0, 0, b""),
        (0, 0, b""),
        (0, 0, b"tall"),
        (0, 1, zero),
        (2, 1, number(b"B\x01\0\x3c")),
        (0, 1, one),
    ]
    .map(|(id, kind, bytes): (u16, u8, &[u8])| {
        let descriptor = (id, kind, bytes.len() as u32, data.len() as u32);
        data.extend(bytes);
        descriptor
    });
    // Each IF's second branch operand points at its IFEND.
    args[8].2 = 6;
    args[17].2 = 11;
    let code = [
        [0, 2, 0, 0],
        [1, 1, 0, 0],
        [2, 3, 0, 0],
        [3, 3, 0, 0],
        [5, 1, 0, 0],
        [0, 2, 0, 0],
        [4, 0, 0, 0],
        [2, 3, 0, 0],
        [3, 3, 0, 0],
        [5, 1, 0, 0],
        [0, 2, 0, 0],
        [4, 0, 0, 0],
        [6, 1, 0, 0],
        [7, 0, 0, 0],
    ];
    let script = script_with_arguments(&code, args.into_iter(), &data);
    let mut members = bundle(481, 8, table, &[("SYSTEM_START", 0)], &[0, 0], script);
    let mut config = file(b"YSCF");
    config.resize(16, 0);
    config.extend(64u32.to_le_bytes());
    config.extend(48u32.to_le_bytes());
    config.resize(78, 0);
    members.push(("yscfg.ybn", config));
    let pac = folder.0.join("pac");
    fs::create_dir(&pac).unwrap();
    write_archive(&pac.join("bn.ypf"), &members);

    let out = folder.0.join("frame.png");
    success(
        Command::new(env!("CARGO_BIN_EXE_yuris"))
            .arg("render")
            .arg(&folder.0)
            .args(["--at", "frame:1", "--out"])
            .arg(&out)
            .output()
            .unwrap(),
    );
    let pixels = yuris_host::decode(&fs::read(out).unwrap()).unwrap();
    assert_eq!(pixels.dimensions(), (80, 60));

    let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .output()
        .unwrap();
    assert_eq!(success(output), "wide\ntall\n");
}

#[test]
fn render_refuses_a_line_target_that_never_reaches_a_click_wait() {
    let folder = Temp::new();
    let table = b"WORD\0\x01\0\x03\0END\0\0";
    let code = [[0, 1], [0, 1], [1, 0]];
    let mut data = Vec::new();
    let mut args = Vec::new();
    for text in [b"a".as_slice(), b"b"] {
        args.push((0, 0, text.len() as u32, data.len() as u32));
        data.extend(text);
    }
    let (script, _) = inline_script(247, &code, args, &data);
    let mut members = bundle(247, 2, table, &[("SYSTEM_START", 0)], &[0, 0], script);
    members.push(("yscfg.ybn", config_247()));
    let pac = folder.0.join("pac");
    fs::create_dir(&pac).unwrap();
    write_archive(&pac.join("bn.ypf"), &members);
    let out = folder.0.join("frame.png");
    let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("render")
        .arg(&folder.0)
        .args(["--at", "line:1", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("not reached at a click wait"), "{stderr}");
    assert!(!out.exists());
}

#[test]
fn render_lists_text_and_window_operands_it_does_not_draw() {
    let folder = Temp::new();
    let table =
        b"WORD\0\x01\0\x03\0TEXT\0\x01SPEED\0\0\0WINDOW\0\x02NO\0\0\0MOVE\0\0\0END\0\0SOUND\0\0CG\0\x04ID\0\x01\0TEX\0\0\0FID\0\x01\0F\0\0\0";
    let code = [
        [1, 1],
        [2, 1],
        [2, 1],
        [4, 0],
        [4, 0],
        [5, 4],
        [0, 1],
        [3, 0],
    ];
    let mut data = Vec::new();
    let mut args = Vec::new();
    let mut operand = |id, kind, value: &[u8]| {
        args.push((id, kind, value.len() as u32, data.len() as u32));
        data.extend(value);
    };
    operand(0, 1, b"B\x01\0\x01");
    operand(1, 1, b"B\x01\0\x01");
    operand(0, 1, b"B\x01\0\x01");
    operand(0, 3, b"M\x03\0\"m\"");
    operand(1, 1, b"B\x01\0\x01");
    operand(2, 3, b"M\x03\0\"n\"");
    operand(3, 1, b"B\x01\0\x05");
    operand(0, 0, b"a");
    let (script, _) = inline_script(247, &code, args, &data);
    let mut members = bundle(247, 6, table, &[("SYSTEM_START", 0)], &[0, 0], script);
    members.push(("yscfg.ybn", config_247()));
    let pac = folder.0.join("pac");
    fs::create_dir(&pac).unwrap();
    write_archive(&pac.join("bn.ypf"), &members);
    let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("render")
        .arg(&folder.0)
        .args(["--at", "line:1", "--out"])
        .arg(folder.0.join("frame.png"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    for stub in [
        "stubbed TEXT SPEED: 1",
        "stubbed WINDOW MOVE: 1",
        "stubbed WINDOW NO other than 0: 1",
        "stubbed CG TEX: 1",
        "stubbed CG FID: 1",
        "stubbed CG F: 1",
    ] {
        assert!(stderr.contains(stub), "{stub}\n{stderr}");
    }
    assert!(!stderr.contains("stubbed SOUND"), "{stderr}");
}

#[test]
fn taskinfo_line0_reads_the_outermost_gosub_caller() {
    let folder = Temp::new();
    let pac = folder.0.join("pac");
    fs::create_dir(&pac).unwrap();
    let mut commands = file(b"YSCM");
    commands.extend(7u32.to_le_bytes());
    commands.extend(0u32.to_le_bytes());
    commands.extend(
        b"WORD\0\x01\0\x03\0GOSUB\0\x01#\0\x02\0TASKINFO\0\x02LINE0\0\0\0LET\0\0\0IF\0\0IFEND\0\0RETURN\0\0END\0\0",
    );
    let mut labels = file(b"YSLB");
    labels.extend(3u32.to_le_bytes());
    labels.extend([0; 1024]);
    for (name, target) in [("SYSTEM_START", 0u32), ("sub", 7), ("sub2", 9)] {
        labels.push(name.len() as u8);
        labels.extend(name.as_bytes());
        labels.extend(0u32.to_le_bytes());
        labels.extend(target.to_le_bytes());
        labels.extend(1u16.to_le_bytes());
        labels.extend([0, 0]);
    }
    let mut vars = file(b"YSVR");
    vars.extend(0u16.to_le_bytes());
    // @PINT(1) is register slot 53 in the 481 layout.
    let register = b"V\x03\0@\x35\0B\x01\0\x01)\x01\0\0".as_slice();
    let mut resources = Vec::new();
    let mut args = Vec::new();
    let mut operand = |id, kind, bytes: &[u8]| {
        args.push((id, kind, bytes.len() as u32, resources.len() as u32));
        resources.extend(bytes);
    };
    let query = |operand: &mut dyn FnMut(u16, u8, &[u8]), line: u8| {
        operand(0, 1, b"B\x01\0\x01");
        operand(1, 1, register);
        operand(0, 1, &[register, &[b'B', 1, 0, line], b"=\0\0"].concat());
        operand(0, 0, b"");
        operand(0, 0, b"");
    };
    // Instruction i is on source line 11 + i.
    operand(0, 0, b"a");
    query(&mut operand, 12);
    operand(0, 0, b"current");
    operand(0, 3, b"M\x05\0\"sub\"");
    operand(0, 3, b"M\x06\0\"sub2\"");
    query(&mut operand, 16);
    operand(0, 0, b"outermost caller");
    // Each IF's second branch operand points at its IFEND.
    args[5].2 = 4;
    args[13].2 = 12;
    let main = script_with_arguments(
        &[
            [0, 1, 0, 0],
            [2, 2, 0, 0],
            [3, 3, 0, 0],
            [0, 1, 0, 0],
            [4, 0, 0, 0],
            [1, 1, 0, 0],
            [6, 0, 0, 0],
            [1, 1, 0, 0],
            [5, 0, 0, 0],
            [2, 2, 0, 0],
            [3, 3, 0, 0],
            [0, 1, 0, 0],
            [4, 0, 0, 0],
            [5, 0, 0, 0],
        ],
        args.into_iter(),
        &resources,
    );
    write_archive(
        &pac.join("bn.ypf"),
        &[
            ("ysc.ybn", whole(commands)),
            ("ysl.ybn", labels),
            ("ysv.ybn", vars),
            ("yst00001.ybn", main),
        ],
    );
    let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(&folder.0)
        .output()
        .unwrap();
    assert_eq!(success(output), "a\ncurrent\noutermost caller\n");
}
