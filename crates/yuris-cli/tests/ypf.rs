use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

mod common;

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let temp = std::env::temp_dir().canonicalize().unwrap();
        loop {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = temp.join(format!("yuris-cli-{}-{sequence}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        }
    }

    fn input(&self, entries: &[Record<'_>]) {
        write_fixture(&self.0.join("in.ypf"), entries);
    }

    fn output(&self) -> PathBuf {
        self.0.join("out")
    }

    fn command(&self, action: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_yuris"));
        command.args(["ypf", action]).arg(self.0.join("in.ypf"));
        command
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Record<'a> {
    name: &'a [u8],
    length_byte: u8,
    data: &'a [u8],
    unpacked: Option<u32>,
}

fn write_fixture(path: &Path, entries: &[Record<'_>]) {
    let index_end = 32
        + entries
            .iter()
            .map(|record| 27 + record.name.len())
            .sum::<usize>();
    let mut bytes = b"YPF\0".to_vec();
    bytes.extend(481u32.to_le_bytes());
    bytes.extend((entries.len() as u32).to_le_bytes());
    bytes.extend((index_end as u32).to_le_bytes());
    bytes.resize(32, 0);
    let mut offset = index_end as u64;
    for record in entries {
        let packed = record.data.len() as u32;
        bytes.extend(common::murmur2(record.name).to_le_bytes());
        bytes.push(record.length_byte);
        bytes.extend(record.name.iter().map(|byte| byte ^ 0xff));
        bytes.extend([0, u8::from(record.unpacked.is_some())]);
        bytes.extend(record.unpacked.unwrap_or(packed).to_le_bytes());
        bytes.extend(packed.to_le_bytes());
        bytes.extend(offset.to_le_bytes());
        bytes.extend(0x0000_0021u32.to_le_bytes());
        offset += u64::from(packed);
    }
    for record in entries {
        bytes.extend(record.data);
    }
    fs::write(path, bytes).unwrap();
}

fn stored(name: &[u8], length_byte: u8) -> Record<'_> {
    Record {
        name,
        length_byte,
        data: b"abc",
        unpacked: None,
    }
}

#[test]
fn lists_shift_jis_and_extracts_only_the_exact_selection() {
    let dir = TestDir::new();
    // 0x5c is part of ソ, so it must not split this path component.
    dir.input(&[
        stored(b"assets\\\x83\x5c.bin", !19),
        stored(b"other.txt", !11),
    ]);

    let listed = dir.command("list").output().unwrap();
    assert!(listed.status.success(), "{listed:?}");
    assert_eq!(
        String::from_utf8(listed.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        [
            "assets\\ソ.bin\t3\t3\tfalse\t108\t06e41c25\t00000021",
            "other.txt\t3\t3\tfalse\t111\tdc308e5a\t00000021",
        ],
    );

    let missed = dir
        .command("extract")
        .arg(dir.output())
        .args(["--name", "ASSETS\\ソ.bin"])
        .output()
        .unwrap();
    assert!(!missed.status.success());
    assert!(String::from_utf8_lossy(&missed.stderr).contains("no entry named"));
    assert!(!dir.output().exists());

    let selected = dir
        .command("extract")
        .arg(dir.output())
        .args(["--name", "assets\\ソ.bin"])
        .output()
        .unwrap();
    assert!(selected.status.success(), "{selected:?}");
    assert_eq!(
        fs::read(dir.output().join("assets").join("ソ.bin")).unwrap(),
        b"abc"
    );
    assert!(!dir.output().join("other.txt").exists());
}

#[test]
fn rejects_traversal_and_unsafe_windows_names_before_writing() {
    let dir = TestDir::new();
    let unsafe_names: &[(&[u8], u8)] = &[
        (b"../bad", !53),
        (b"..\\bad", !53),
        (b"/bad", !4),
        (b"\\bad", !4),
        (b"C:bad", !5),
        (b"file:stream", !9),
        (b"CON.txt", !7),
        (b"bad. ", !5),
    ];
    for &(name, length_byte) in unsafe_names {
        dir.input(&[stored(b"safe.bin", !8), stored(name, length_byte)]);
        let result = dir.command("extract").arg(dir.output()).output().unwrap();
        assert!(!result.status.success(), "{name:?}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("unsafe entry path"),
            "{result:?}"
        );
        assert!(!dir.output().exists());
    }
    assert!(!dir.0.join("bad").exists());
}

#[test]
fn rejects_case_and_file_directory_collisions_before_writing() {
    let dir = TestDir::new();
    let cases: [[(&[u8], u8); 2]; 4] = [
        [(b"a.txt", !5), (b"A.TXT", !5)],
        [(b"A", !1), (b"a\\b", !72)],
        [(b"a\\b", !72), (b"A", !1)],
        [(b"sub/a.txt", !11), (b"SUB\\A.TXT", !11)],
    ];
    for [(left, left_size), (right, right_size)] in cases {
        dir.input(&[
            stored(b"safe.bin", !8),
            stored(left, left_size),
            stored(right, right_size),
        ]);
        let result = dir.command("extract").arg(dir.output()).output().unwrap();
        assert!(!result.status.success());
        assert!(!dir.output().exists(), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("output path collision"));
    }
    dir.input(&[stored(b"a\\x", !72), stored(b"a/y", !72)]);
    let result = dir.command("extract").arg(dir.output()).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read(dir.output().join("a").join("x")).unwrap(), b"abc");
    assert_eq!(fs::read(dir.output().join("a").join("y")).unwrap(), b"abc");
}

#[test]
fn leaves_an_existing_file_intact() {
    let dir = TestDir::new();
    dir.input(&[stored(b"safe.bin", !8)]);
    fs::create_dir(dir.output()).unwrap();
    let target = dir.output().join("safe.bin");
    fs::write(&target, b"existing").unwrap();
    let result = dir.command("extract").arg(dir.output()).output().unwrap();
    assert!(!result.status.success());
    assert_eq!(fs::read(target).unwrap(), b"existing");
}

#[test]
fn removes_partial_output_after_a_decode_error() {
    let dir = TestDir::new();
    dir.input(&[Record {
        name: b"bad.bin",
        length_byte: !7,
        data: &[0, 0],
        unpacked: Some(4),
    }]);
    let result = dir.command("extract").arg(dir.output()).output().unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("invalid zlib header"));
    assert!(!dir.output().join("bad.bin").exists());
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_entry_parent() {
    let dir = TestDir::new();
    dir.input(&[stored(b"sub/safe.bin", !16)]);
    let elsewhere = dir.0.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::create_dir(dir.output()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.output().join("sub")).unwrap();
    let result = dir.command("extract").arg(dir.output()).output().unwrap();
    assert!(!result.status.success(), "{result:?}");
    assert!(!elsewhere.join("safe.bin").exists());
}
