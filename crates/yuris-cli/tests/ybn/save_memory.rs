use super::*;

fn save_memory(vm: &mut Fixture, slot: i64) {
    vm.emit("SAVE", &[("MEM", integer(slot))]);
}

fn load_memory(vm: &mut Fixture, slot: i64, dno: i64) {
    vm.emit(
        "LOAD",
        &[
            ("MEM", integer(slot)),
            ("DNO", integer(dno)),
            ("LET", scalar()),
        ],
    );
}

fn load_bundle(vm: &mut Fixture, name: &str) {
    vm.emit("LOAD", &[("FILE", string(name)), ("DNO", integer(1024))]);
}

#[test]
fn memory_slots_keep_immediate_snapshots_at_both_ends_of_the_bank() {
    for version in [481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        for (slot, value) in [(0, i64::MIN + 3), (499, 0x1122_3344_5566_7788)] {
            set(&mut vm, value);
            stage(&mut vm, 1);
            set(&mut vm, 99);
            save_memory(&mut vm, slot);
        }
        for slot in [0, 499] {
            load_memory(&mut vm, slot, 1);
            vm.emit("_", &[("", scalar())]);
        }
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "-9223372036854775805\n1234605616436508552\n"
        );
        assert!(!folder.0.join("save").exists());
    }
}

#[test]
fn a_memory_write_replaces_the_slot_and_saveend_leaves_the_bank_alive() {
    for version in [481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        set(&mut vm, 23);
        stage(&mut vm, 1);
        save_memory(&mut vm, 7);
        vm.emit("SAVEEND", &[]);
        set(&mut vm, 41);
        stage(&mut vm, 2);
        save_memory(&mut vm, 7);
        vm.emit("SAVEEND", &[]);
        set(&mut vm, 99);
        load_memory(&mut vm, 7, 1);
        vm.emit("_", &[("", scalar())]);
        load_memory(&mut vm, 7, 2);
        vm.emit("_", &[("", scalar())]);
        assert_eq!(success(vm.execute_version(version, false).0), "99\n41\n");
    }
}

#[test]
fn memory_writes_take_dno_one_through_1022_then_clear_all_staging() {
    for version in [481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        set(&mut vm, 23);
        for dno in [1, 1022, 1023] {
            stage(&mut vm, dno);
        }
        save_memory(&mut vm, 99999);
        save_memory(&mut vm, 4);
        for dno in [1, 1022, 1023, 1024] {
            set(&mut vm, 99);
            load_memory(&mut vm, 4, dno);
            vm.emit("_", &[("", scalar())]);
        }
        flush(&mut vm, "consumed.sd");
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "23\n23\n99\n99\n"
        );
        let bytes = fs::read(folder.0.join("save/consumed.sd")).unwrap();
        assert_eq!(word(&bytes, 8), 0);
        assert!(bytes[16..0x1010].iter().all(|&byte| byte == 0));
    }
}

#[test]
fn a_file_bundle_restores_the_memory_bank_without_a_let_operand() {
    for version in [481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        for (slot, value) in [(0, 17), (499, i64::MAX - 5)] {
            set(&mut vm, value);
            stage(&mut vm, 1);
            save_memory(&mut vm, slot);
        }
        save_memory(&mut vm, 99999);
        set(&mut vm, 29);
        stage(&mut vm, 3);
        save_memory(&mut vm, 99999);
        flush(&mut vm, "bank.sd");
        for slot in [0, 27, 499] {
            set(&mut vm, 71);
            stage(&mut vm, 1);
            save_memory(&mut vm, slot);
        }
        load_bundle(&mut vm, "bank.sd");
        for slot in [0, 499] {
            load_memory(&mut vm, slot, 1);
            vm.emit("_", &[("", scalar())]);
        }
        // Unpacking clears slot 27's used length but retains its old buffer.
        load_memory(&mut vm, 27, 1);
        vm.emit("_", &[("", scalar())]);
        save_memory(&mut vm, 99999);
        flush(&mut vm, "bank-again.sd");
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "17\n9223372036854775802\n71\n"
        );
        let first = fs::read(folder.0.join("save/bank.sd")).unwrap();
        let second = fs::read(folder.0.join("save/bank-again.sd")).unwrap();
        assert_eq!(word(&first, 8), 2, "packing must keep ordinary staging");
        assert_eq!(word(&second, 8), 1);
        let first_at = word(&first, 12 + 1024 * 4) as usize;
        let second_at = word(&second, 12 + 1024 * 4) as usize;
        assert_eq!(&first[first_at..], &second[second_at..]);
        assert_eq!(first[first_at + 4..first_at + 8], [0, 1, 0, 0]);
    }
}

#[test]
fn packing_the_bank_precedes_dno_group_and_file_operations() {
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    set(&mut vm, 23);
    stage(&mut vm, 1);
    vm.emit(
        "SAVE",
        &[
            ("MEM", integer(99999)),
            ("DNO", integer(0)),
            ("SET", integer(19)),
            ("G_INT", integer(1)),
            ("FILE", string("ignored.sd")),
        ],
    );
    flush(&mut vm, "packed.sd");
    set(&mut vm, 99);
    load(&mut vm, "packed.sd", 1);
    vm.emit("_", &[("", scalar())]);
    assert_eq!(success(vm.execute_version(555, false).0), "23\n");
    assert!(!folder.0.join("save/ignored.sd").exists());
    let bytes = fs::read(folder.0.join("save/packed.sd")).unwrap();
    assert_eq!(word(&bytes, 8), 2);
    let at = word(&bytes, 12 + 1024 * 4) as usize;
    assert_eq!(word(&bytes, at + 8), 4000);
    assert_eq!(word(&bytes, at + 12), 4000);
    assert!(bytes[at + 16..].iter().all(|&byte| byte == 0));
}

#[test]
fn a_memory_source_or_destination_takes_precedence_over_file() {
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    set(&mut vm, 23);
    stage(&mut vm, 1);
    vm.emit(
        "SAVE",
        &[("MEM", integer(4)), ("FILE", string("unused.sd"))],
    );
    set(&mut vm, 99);
    vm.emit(
        "LOAD",
        &[
            ("MEM", integer(4)),
            ("FILE", string("missing.sd")),
            ("DNO", integer(1)),
            ("LET", scalar()),
        ],
    );
    vm.emit("_", &[("", scalar())]);
    assert_eq!(success(vm.execute_version(555, false).0), "23\n");
    assert!(!folder.0.join("save").exists());
}

#[test]
fn memory_numbers_use_the_native_signed_32_bit_width() {
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    set(&mut vm, 23);
    stage(&mut vm, 1);
    save_memory(&mut vm, 0x1_0000_01f3);
    save_memory(&mut vm, 0x1_0001_869f);
    flush(&mut vm, "narrow.sd");
    set(&mut vm, 99);
    load_bundle(&mut vm, "narrow.sd");
    load_memory(&mut vm, 0x2_0000_01f3, 1);
    vm.emit("_", &[("", scalar())]);
    assert_eq!(success(vm.execute_version(555, false).0), "23\n");
}

#[test]
fn memory_file_sentinels_select_file_after_32_bit_narrowing() {
    for version in [481, 555] {
        for sentinel in [-1, 0xffff_ffff, 0x1_ffff_ffff] {
            let folder = Temp::new();
            let mut vm = fixture(&folder);
            set(&mut vm, 42);
            stage(&mut vm, 1);
            vm.emit(
                "SAVE",
                &[("FILE", string("sentinel.sd")), ("MEM", integer(sentinel))],
            );
            set(&mut vm, 99);
            vm.emit(
                "LOAD",
                &[
                    ("FILE", string("sentinel.sd")),
                    ("MEM", integer(sentinel)),
                    ("DNO", integer(1)),
                    ("LET", scalar()),
                ],
            );
            vm.emit("_", &[("", scalar())]);
            assert_eq!(success(vm.execute_version(version, false).0), "42\n");
        }
    }
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    save_memory(&mut vm, -1);
    let output = vm.execute_version(555, false).0;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("missing save filename"));
}

#[test]
fn memory_record_numbers_use_the_native_signed_32_bit_width() {
    for version in [481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        set(&mut vm, 42);
        stage(&mut vm, 0x1_0000_0001);
        save_memory(&mut vm, 3);
        set(&mut vm, 99);
        load_memory(&mut vm, 3, 0x2_0000_0001);
        vm.emit("_", &[("", scalar())]);
        set(&mut vm, 73);
        stage(&mut vm, 0x3_0000_0002);
        flush(&mut vm, "narrow-dno.sd");
        set(&mut vm, 99);
        load(&mut vm, "narrow-dno.sd", -0xffff_fffe);
        vm.emit("_", &[("", scalar())]);
        assert_eq!(success(vm.execute_version(version, false).0), "42\n73\n");
    }
}

#[test]
fn memory_saves_restore_nonuniform_string_arrays() {
    for version in [481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        vm.variables = Some(variables(version, 3, &[2]));
        vm.emit("LET", &[("LET", array(b'$')), ("SET", string("first"))]);
        vm.emit(
            "LET",
            &[("LET", cell(b'$', &[1])), ("SET", string("second"))],
        );
        vm.emit("SAVE", &[("DNO", integer(1)), ("SET", array(b'$'))]);
        save_memory(&mut vm, 1);
        vm.emit("LET", &[("LET", array(b'$')), ("SET", string("changed"))]);
        vm.emit(
            "LOAD",
            &[
                ("MEM", integer(1)),
                ("DNO", integer(1)),
                ("LET", array(b'$')),
            ],
        );
        for index in [0, 1] {
            vm.emit("_", &[("", cell(b'$', &[index]))]);
        }
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "first\nsecond\n"
        );
    }
}
