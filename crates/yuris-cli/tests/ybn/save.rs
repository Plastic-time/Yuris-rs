use super::c3::{Fixture, integer, string};
use super::{Temp, fs, success};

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
    vm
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
    original.extend(57u32.to_le_bytes());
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
