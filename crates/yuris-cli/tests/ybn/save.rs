use super::c3::{Fixture, integer, string};
use super::{Temp, fs, success};

#[path = "save_actions.rs"]
mod actions;
#[path = "save_groups.rs"]
mod groups;
#[path = "save_images.rs"]
mod images;
#[path = "save_memory.rs"]
mod memory;

fn scalar() -> Vec<u8> {
    b"H\x03\0@\xe8\x03".to_vec()
}

fn set(vm: &mut Fixture, number: i64) {
    vm.emit("LET", &[("LET", scalar()), ("SET", integer(number))]);
}

fn stage(vm: &mut Fixture, dno: i64) {
    vm.emit("SAVE", &[("DNO", integer(dno)), ("SET", scalar())]);
}

fn flush(vm: &mut Fixture, name: &str) {
    vm.emit("SAVE", &[("FILE", string(name))]);
}

fn load(vm: &mut Fixture, name: &str, dno: i64) {
    vm.emit(
        "LOAD",
        &[
            ("FILE", string(name)),
            ("DNO", integer(dno)),
            ("LET", scalar()),
        ],
    );
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn fixture(folder: &Temp) -> Fixture {
    let mut vm = Fixture::default();
    vm.game_root = Some(folder.0.clone());
    vm.binary = std::env::var_os("YURIS_SAVE_TEST_BINARY").map(Into::into);
    vm
}

fn variables(version: u32, kind: u8, dimensions: &[u32]) -> Vec<u8> {
    let mut bytes = vec![1, 0, 1];
    if matches!(version, 481 | 555) {
        bytes.push(0);
    }
    bytes.extend(0u16.to_le_bytes());
    bytes.extend(1000u16.to_le_bytes());
    bytes.extend([kind, dimensions.len() as u8]);
    for dimension in dimensions {
        bytes.extend(dimension.to_le_bytes());
    }
    if kind == 3 {
        bytes.extend(0u16.to_le_bytes());
    } else {
        bytes.extend(0u64.to_le_bytes());
    }
    bytes
}

fn array(prefix: u8) -> Vec<u8> {
    vec![b'v', 3, 0, prefix, 0xe8, 3]
}

fn cell(prefix: u8, indices: &[i64]) -> Vec<u8> {
    let mut bytes = vec![b'V', 3, 0, prefix, 0xe8, 3];
    for &index in indices {
        bytes.extend(integer(index));
    }
    bytes.extend(b")\x01\0\0");
    bytes
}

#[test]
fn ordinary_files_round_trip_in_all_five_script_versions() {
    for version in [247, 290, 500, 481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        set(&mut vm, -0x1122_3344_5566_7788);
        stage(&mut vm, 1);
        flush(&mut vm, "versions.sd");
        set(&mut vm, 9);
        load(&mut vm, "versions.sd", 1);
        vm.emit("_", &[("", scalar())]);
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "-1234605616436508552\n",
            "version {version}"
        );
    }
}

#[test]
fn load_skips_an_absent_file_operand_and_reports_a_missing_file() {
    for version in [247, 290, 500, 481, 555] {
        // Every original LOAD reads an absent FILE through a null pointer
        // and crashes. The VM skips the command.
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        set(&mut vm, 42);
        vm.emit("LOAD", &[("DNO", integer(1)), ("LET", scalar())]);
        vm.emit("_", &[("", scalar())]);
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "42\n",
            "version {version}"
        );
        // A file that does not exist gets the native diagnostic 102100.
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        load(&mut vm, "absent.sd", 1);
        let output = vm.execute_version(version, false).0;
        assert!(!output.status.success(), "version {version}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("missing save file"), "{stderr}");
    }
}

#[test]
fn file_load_restores_a_whole_multidimensional_integer_array() {
    for version in [247, 290, 500, 481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        vm.variables = Some(variables(version, 1, &[2, 3]));
        vm.emit("LET", &[("LET", array(b'@')), ("SET", integer(17))]);
        vm.emit("LET", &[("LET", cell(b'@', &[1, 2])), ("SET", integer(41))]);
        vm.emit("SAVE", &[("DNO", integer(1)), ("SET", array(b'@'))]);
        flush(&mut vm, "matrix.sd");
        vm.emit("LET", &[("LET", array(b'@')), ("SET", integer(-1))]);
        vm.emit(
            "LOAD",
            &[
                ("FILE", string("matrix.sd")),
                ("DNO", integer(1)),
                ("LET", array(b'@')),
            ],
        );
        for indices in [[0, 0], [1, 2]] {
            vm.emit("_", &[("", cell(b'@', &indices))]);
        }
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "17\n41\n",
            "version {version}"
        );
    }
}

#[test]
fn file_load_restores_a_whole_string_array() {
    for version in [247, 290, 500, 481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        vm.variables = Some(variables(version, 3, &[2]));
        vm.emit("LET", &[("LET", array(b'$')), ("SET", string("first"))]);
        vm.emit(
            "LET",
            &[("LET", cell(b'$', &[1])), ("SET", string("second"))],
        );
        vm.emit("SAVE", &[("DNO", integer(1)), ("SET", array(b'$'))]);
        flush(&mut vm, "strings.sd");
        vm.emit("LET", &[("LET", array(b'$')), ("SET", string("changed"))]);
        vm.emit(
            "LOAD",
            &[
                ("FILE", string("strings.sd")),
                ("DNO", integer(1)),
                ("LET", array(b'$')),
            ],
        );
        for index in [0, 1] {
            vm.emit("_", &[("", cell(b'$', &[index]))]);
        }
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "first\nsecond\n",
            "version {version}"
        );
    }
}

#[test]
fn a_string_cell_load_uses_the_native_flat_zero_destination() {
    for version in [247, 290, 500, 481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        vm.variables = Some(variables(version, 3, &[2]));
        vm.emit(
            "LET",
            &[("LET", cell(b'$', &[1])), ("SET", string("saved-cell"))],
        );
        vm.emit("SAVE", &[("DNO", integer(1)), ("SET", cell(b'$', &[1]))]);
        flush(&mut vm, "cell.sd");
        vm.emit("LET", &[("LET", array(b'$')), ("SET", string("changed"))]);
        vm.emit(
            "LOAD",
            &[
                ("FILE", string("cell.sd")),
                ("DNO", integer(1)),
                ("LET", cell(b'$', &[1])),
            ],
        );
        for index in [0, 1] {
            vm.emit("_", &[("", cell(b'$', &[index]))]);
        }
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "saved-cell\nchanged\n",
            "version {version}"
        );
    }
}

#[test]
fn group_flags_with_a_value_destination_remain_unsupported() {
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    set(&mut vm, 17);
    stage(&mut vm, 1);
    flush(&mut vm, "groups.sd");
    vm.emit(
        "LOAD",
        &[
            ("FILE", string("groups.sd")),
            ("DNO", integer(1)),
            ("LET", scalar()),
            ("G_INT", integer(1)),
        ],
    );
    let (output, _) = vm.execute_version(555, false);
    assert!(
        !output.status.success(),
        "an unverified destination form must be rejected"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("unsupported destination operands with group load flags")
    );
}

#[test]
fn saving_strings_that_the_modern_reader_cannot_load_keeps_the_old_file() {
    for version in [481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        vm.variables = Some(variables(version, 3, &[]));
        let text = vec![b'H', 3, 0, b'$', 0xe8, 3];
        vm.emit("LET", &[("LET", text.clone()), ("SET", string("previous"))]);
        vm.emit("SAVE", &[("DNO", integer(1)), ("SET", text.clone())]);
        flush(&mut vm, "long.sd");
        vm.emit(
            "LET",
            &[("LET", text.clone()), ("SET", string(&"x".repeat(256)))],
        );
        for _ in 0..4 {
            let mut double = [text.clone(), text.clone()].concat();
            double.extend(b"+\0\0");
            vm.emit("LET", &[("LET", text.clone()), ("SET", double)]);
        }
        let mut too_long = [text.clone(), string("x")].concat();
        too_long.extend(b"+\0\0");
        vm.emit("LET", &[("LET", text.clone()), ("SET", too_long)]);
        vm.emit("SAVE", &[("DNO", integer(1)), ("SET", text)]);
        flush(&mut vm, "long.sd");
        let (output, _) = vm.execute_version(version, false);
        assert!(
            !output.status.success(),
            "a 4097-byte string must be refused"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("save string exceeds the native load limit"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bytes = fs::read(folder.0.join("save/long.sd")).unwrap();
        assert!(bytes.ends_with(b"previous"));
    }
}

#[test]
fn save_fixture_reads_nonzero_integers_before_any_io() {
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    set(&mut vm, 0x1122_3344_5566_7788);
    vm.emit("_", &[("", scalar())]);
    let (output, _) = vm.execute_version(555, false);
    assert_eq!(success(output), "1234605616436508552\n");
    assert!(!folder.0.join("save").exists());
}

#[test]
fn save_file_keeps_the_value_at_the_save_instruction() {
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    set(&mut vm, 42);
    stage(&mut vm, 1);
    set(&mut vm, 99);
    flush(&mut vm, "snapshot");
    set(&mut vm, -7);
    load(&mut vm, "snapshot.sd", 1);
    vm.emit("_", &[("", scalar())]);
    let (output, _) = vm.execute_version(555, false);
    assert_eq!(success(output), "42\n");
    let path = folder.0.join("save/snapshot.sd");
    assert!(path.is_file(), "SAVE must publish a save file");
    let bytes = fs::read(path).unwrap();
    assert_eq!(&bytes[..4], b"YSSD");
    assert_eq!(word(&bytes, 4), 0x1e0);
    assert_eq!(word(&bytes, 12), 1024);
    let record = word(&bytes, 16) as usize;
    assert!(record >= 0x1010);
    assert_eq!(word(&bytes, record), 1);
    assert_eq!(bytes[record + 4], 0);
    assert_eq!(
        u16::from_le_bytes(bytes[record + 6..record + 8].try_into().unwrap()),
        1000
    );
}

#[test]
fn only_version_247_lets_a_second_save_replace_a_staged_record() {
    for version in [247, 290, 500, 481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        for value in [17, 23] {
            set(&mut vm, value);
            stage(&mut vm, 1);
        }
        flush(&mut vm, "twice.sd");
        load(&mut vm, "twice.sd", 1);
        vm.emit("_", &[("", scalar())]);
        let output = vm.execute_version(version, false).0;
        if version == 247 {
            assert_eq!(success(output), "23\n");
        } else {
            assert!(!output.status.success(), "version {version}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("duplicate staged save record"), "{stderr}");
        }
    }
}

#[test]
fn saveend_discards_staged_records_before_the_next_file() {
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    set(&mut vm, 23);
    stage(&mut vm, 1);
    vm.emit("SAVEEND", &[]);
    set(&mut vm, 81);
    stage(&mut vm, 2);
    flush(&mut vm, "after-clear.sd");
    let (output, _) = vm.execute_version(555, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = folder.0.join("save/after-clear.sd");
    assert!(path.is_file(), "SAVE must publish the remaining record");
    let bytes = fs::read(path).unwrap();
    assert_eq!(word(&bytes, 16), 0, "SAVEEND must remove DNO 1");
    assert!(word(&bytes, 20) >= 0x1010, "DNO 2 must remain");
}

#[test]
fn a_successful_save_consumes_the_previous_staging_window() {
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    set(&mut vm, 23);
    stage(&mut vm, 1);
    flush(&mut vm, "first.sd");
    set(&mut vm, 81);
    stage(&mut vm, 2);
    flush(&mut vm, "second.sd");
    let (output, _) = vm.execute_version(555, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = folder.0.join("save/second.sd");
    assert!(path.is_file(), "SAVE must publish a second file");
    let bytes = fs::read(path).unwrap();
    assert_eq!(word(&bytes, 16), 0, "DNO 1 belongs to the first file");
    assert!(word(&bytes, 20) >= 0x1010);
}

#[test]
fn loading_a_synthetic_save_updates_the_script_variable() {
    // The record uses a raw Snappy literal. The payload is type/rank/length/i64.
    let mut raw = Vec::new();
    for field in [1u32, 0, 8] {
        raw.extend(field.to_le_bytes());
    }
    raw.extend(0x1122_3344_5566_7788i64.to_le_bytes());
    let mut packed = vec![raw.len() as u8, ((raw.len() - 1) << 2) as u8];
    packed.extend(&raw);
    let mut bytes = vec![0; 0x1010];
    bytes[..4].copy_from_slice(b"YSSD");
    bytes[4..8].copy_from_slice(&0x1e0u32.to_le_bytes());
    bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
    bytes[12..16].copy_from_slice(&1024u32.to_le_bytes());
    bytes[16..20].copy_from_slice(&0x1010u32.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes.extend([0, 1]);
    bytes.extend(1000u16.to_le_bytes());
    bytes.extend((packed.len() as u32).to_le_bytes());
    bytes.extend((raw.len() as u32).to_le_bytes());
    bytes.extend(packed);
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    vm.assets.push(("save/input.sd".into(), bytes));
    load(&mut vm, "input.sd", 1);
    vm.emit("_", &[("", scalar())]);
    let (output, _) = vm.execute_version(555, false);
    assert_eq!(success(output), "1234605616436508552\n");
}

#[test]
fn saving_another_dno_preserves_an_unknown_record() {
    let mut original = vec![0; 0x1010];
    original[..4].copy_from_slice(b"YSSD");
    for (at, value) in [(4, 0x1e0u32), (8, 1), (12, 1024), (20, 0x1010)] {
        original[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    original.extend(2u32.to_le_bytes());
    original.extend([203, 39, 0x23, 0x81]);
    original.extend(6u32.to_le_bytes());
    original.extend(u32::MAX.to_le_bytes());
    original.extend(b"opaque");
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    vm.assets.push(("save/keep.sd".into(), original.clone()));
    set(&mut vm, 19);
    stage(&mut vm, 1);
    flush(&mut vm, "keep.sd");
    let (output, _) = vm.execute_version(555, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let changed = fs::read(folder.0.join("save/keep.sd")).unwrap();
    assert!(word(&changed, 16) >= 0x1010, "the new DNO must be indexed");
    let kept = word(&changed, 20) as usize;
    assert_eq!(&changed[kept..kept + 22], &original[0x1010..]);
}

#[test]
fn saving_refuses_an_unknown_container_without_changing_it() {
    let original = b"synthetic-unknown-container";
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    vm.assets
        .push(("save/foreign.sd".into(), original.to_vec()));
    set(&mut vm, 19);
    stage(&mut vm, 1);
    flush(&mut vm, "foreign.sd");
    let (output, _) = vm.execute_version(555, false);
    assert!(
        !output.status.success(),
        "an unknown container must be refused"
    );
    assert_eq!(
        fs::read(folder.0.join("save/foreign.sd")).unwrap(),
        original
    );
}
