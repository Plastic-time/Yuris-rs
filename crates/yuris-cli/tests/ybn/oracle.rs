use super::*;

#[cfg(windows)]
#[test]
fn selected_save_engine_reaches_initialization_through_the_oracle_command() {
    let folder = Temp::new();
    run_bundle(
        &folder.0,
        481,
        2,
        b"WORD\0\x01\0\x03\0END\0\0",
        &[("SYSTEM_START", 0)],
        &[0, 0],
        script(
            &[[0, 1, 0, 0], [1, 0, 0, 0], [1, 0, 0, 0]],
            &[(0, 7, 0)],
            b"fixture",
        ),
    );
    let mut settings = [0; 128];
    settings[84..88].copy_from_slice(&1u32.to_le_bytes());
    fs::write(folder.0.join("yssfs.dat"), settings).unwrap();
    fs::write(folder.0.join("input.tsv"), "1\t0\t0\t0\t0\n").unwrap();
    fs::write(
        folder.0.join("environment.tsv"),
        "1\t0\t0\t17\t11\t0\t1\t17\t11\n",
    )
    .unwrap();
    fs::write(
        folder.0.join("manifest.tsv"),
        "YURIS_ORACLE\t1\nwait\t1\t0\t32\ninteger\t1\t1000\n",
    )
    .unwrap();
    let binary = std::env::var_os("YURIS_SAVE_TEST_BINARY")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_yuris").into());
    let store = folder.0.join("physical-store");
    for (name, expected) in [
        ("without-store", "requires YURIS_SAVE_DIR"),
        ("with-store", "os error 2"),
    ] {
        let mut command = Command::new(&binary);
        command
            .arg("oracle")
            .arg(&folder.0)
            .arg("--script")
            .arg(folder.0.join("input.tsv"))
            .arg("--environment")
            .arg(folder.0.join("environment.tsv"))
            .arg("--manifest")
            .arg(folder.0.join("manifest.tsv"))
            .arg("--out")
            .arg(folder.0.join(name))
            .args([
                "--seed",
                "0",
                "--visit",
                "1",
                "--save-engine",
                "missing.exe",
            ])
            .env_remove("YURIS_SAVE_DIR");
        if name == "with-store" {
            command.env("YURIS_SAVE_DIR", &store);
        }
        let output = command.stdin(Stdio::null()).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{name}");
        assert!(stderr.contains(expected), "{name}: {stderr}");
        assert!(!store.exists());
    }
}

/// Runs a small 555 game through the oracle and returns the window of
/// rounds 1 and 2 and the result file.
fn oracle_555_rounds(processors: &str, complete_round: bool) -> ([Vec<u8>; 2], String) {
    use super::c3::{Fixture, integer, string};
    use yuris_host::{Pixel, save_png, surface};

    let folder = Temp::new();
    let game = folder.0.join("game");
    fs::create_dir(&game).unwrap();
    let image = |name: &str, rows: &[&[[u8; 4]]]| {
        let mut pixels = surface(rows[0].len() as i64, rows.len() as i64, [0; 4]).unwrap();
        for (y, row) in rows.iter().enumerate() {
            for (x, color) in row.iter().enumerate() {
                pixels.put_pixel(x as u32, y as u32, Pixel(*color));
            }
        }
        save_png(&game.join(name), &pixels).unwrap();
    };
    image(
        "back.png",
        &[
            &[[184, 86, 157, 255], [128, 108, 18, 255], [60, 60, 60, 255]],
            &[[1, 20, 1, 255], [1, 200, 1, 255], [40, 50, 60, 255]],
        ],
    );
    image(
        "veil.png",
        &[
            &[[238, 163, 194, 216], [84, 90, 120, 118], [33, 66, 99, 150]],
            &[[61, 207, 33, 16], [150, 12, 99, 16], [90, 80, 70, 200]],
        ],
    );
    image("dot.png", &[&[[0, 0, 0, 255]]]);
    let mut vm = Fixture::default();
    // The input clock reads the key map after YSCM's 37 messages.
    vm.command_tail = [vec![0; 37], (0..=255).collect()].concat();
    for (id, z, x, shown) in [("back", 0, 0, 1), ("veil", 1, 0, 1), ("dot", 2, 1, 0)] {
        vm.emit(
            "CG",
            &[
                ("ID", string(id)),
                ("FILE", string(&format!("{id}.png"))),
                ("Z", integer(z)),
                ("X", integer(x)),
                ("E", integer(shown)),
            ],
        );
    }
    vm.emit("WAIT", &[("FRAME", integer(1))]);
    vm.emit("CG", &[("ID", string("dot")), ("A", integer(100))]);
    vm.emit("WAIT", &[("FRAME", integer(1))]);
    // The checkpoint, instruction 6.
    vm.emit("WAIT", &[("FRAME", integer(1))]);
    vm.write_version(555, &game);
    let files = [
        (
            "input.tsv",
            "1\t0\t0\t0\t0\n2\t16\t0\t0\t0\n3\t33\t0\t0\t0\n4\t50\t0\t0\t0\n",
        ),
        ("environment.tsv", "1\t0\t0\t17\t11\t0\t1\t17\t11\n"),
        (
            "manifest.tsv",
            "YURIS_ORACLE\t1\nwait\t1\t6\t56\ninteger\t1\t1000\n",
        ),
        ("rounds.txt", "1\n2\n"),
    ];
    for (name, text) in files {
        fs::write(folder.0.join(name), text).unwrap();
    }
    let out = folder.0.join("out");
    let mut child = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("oracle")
        .arg(&game)
        .arg("--script")
        .arg(folder.0.join("input.tsv"))
        .arg("--environment")
        .arg(folder.0.join("environment.tsv"))
        .arg("--manifest")
        .arg(folder.0.join("manifest.tsv"))
        .arg("--capture-rounds")
        .arg(folder.0.join("rounds.txt"))
        .arg("--out")
        .arg(&out)
        .args(["--seed", "0", "--visit", "1"])
        .args(complete_round.then_some("--complete-checkpoint-round"))
        .args(complete_round.then_some("--trace-input"))
        .env("YURIS_PROCESSORS", processors)
        .env_remove("YURIS_SAVE_DIR")
        .env_remove("YURIS_EXPORT_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"stop\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    if complete_round {
        let point = out.join("point-0001");
        assert_eq!(
            fs::read(point.join("completed-rgba.bin")).unwrap().len(),
            17 * 11 * 4
        );
        assert!(point.join("completed-frame.png").is_file());
        let phase = fs::read_to_string(point.join("pixel-phase.tsv")).unwrap();
        assert!(
            phase.starts_with("state\t1\t3\t33\tbefore_wait_operands\n"),
            "{phase}"
        );
        assert!(phase.contains("after_all_task_passes_before_next_input\t17\t11\n"));
        assert!(phase.ends_with("drained_wait_visit\t1\n"));
        assert_eq!(
            fs::read_to_string(out.join("input-consumption.tsv"))
                .unwrap()
                .lines()
                .count(),
            3
        );
    }
    let round =
        |number: usize| fs::read(out.join(format!("rounds/round-{number:06}/rgba.bin"))).unwrap();
    (
        [round(1), round(2)],
        fs::read_to_string(out.join("result.txt")).unwrap(),
    )
}

// Round 2 redraws only the dot's place, so the veil's pixel at (1,0) is
// drawn without its pair and rounds differently from a fresh drawing. With
// four workers the veil's second row starts a slice and reads that
// worker's empty MM3 instead of the products the first row left.
#[test]
fn oracle_rounds_show_the_kept_555_window_with_the_chosen_workers() {
    let pixel = |frame: &[u8], x: usize, y: usize| -> [u8; 4] {
        let at = 4 * (17 * y + x);
        frame[at..at + 4].try_into().unwrap()
    };
    for (processors, second_row) in [("1", [10, 187, 6, 255]), ("4", [9, 187, 6, 255])] {
        let ([first, second], result) = oracle_555_rounds(processors, false);
        assert!(
            result.ends_with(&format!("draw_workers={processors}\n")),
            "{result}"
        );
        assert_eq!(pixel(&first, 1, 0), [108, 99, 64, 255]);
        assert_eq!(pixel(&second, 1, 0), [107, 99, 65, 255]);
        for frame in [&first, &second] {
            assert_eq!(pixel(frame, 1, 1), second_row, "{processors}");
        }
        let changed: Vec<_> = (0..first.len() / 4)
            .filter(|&index| first[4 * index..4 * index + 4] != second[4 * index..4 * index + 4])
            .collect();
        assert_eq!(changed, [1]);
    }
}

#[test]
fn completed_checkpoint_round_reaches_the_host_through_the_oracle_command() {
    oracle_555_rounds("1", true);
}
