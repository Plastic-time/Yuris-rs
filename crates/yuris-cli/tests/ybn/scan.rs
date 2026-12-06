use super::*;

fn scan(folder: &Path, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_yuris"))
        .arg("run")
        .arg(folder)
        .arg("--scan")
        .args(options)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn scan_reports_end_without_printing_dialogue() {
    let folder = Temp::new();
    loop_bundle(&folder.0, Some(3), Some(b"example"));
    let output = scan(&folder.0, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(stderr.contains("3 dialogue records"), "{stderr}");
    assert!(
        stderr.contains("last instruction: yst00001.ybn:0x2c\t14\tEND"),
        "{stderr}"
    );
    assert!(stderr.contains("stopped: END"), "{stderr}");
}

#[test]
fn scan_keeps_failure_and_first_stub_positions() {
    let folder = Temp::new();
    let main = script(
        &[[0, 1, 0, 0], [1, 0, 0, 0], [1, 0, 0, 0], [2, 0, 0, 0]],
        &[(0, 7, 0)],
        b"example",
    );
    run_bundle(
        &folder.0,
        481,
        3,
        b"WORD\0\x01\0\x03\0LOAD\0\0FUTURE\0\0",
        &[("SYSTEM_START", 0)],
        &[0, 0],
        main,
    );
    let output = scan(&folder.0, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    for expected in [
        "1 dialogue records",
        "last instruction: yst00001.ybn:0x2c\t14\tFUTURE",
        "stubbed LOAD: 2",
        "first stub LOAD: yst00001.ybn:0x24 after 1 dialogue records",
        "unimplemented FUTURE: 1",
        "yst00001.ybn:0x2c FUTURE: unsupported command or operands",
    ] {
        assert!(stderr.contains(expected), "missing {expected}: {stderr}");
    }
}

#[test]
fn scan_marks_a_return_to_title_without_restarting_the_story() {
    let folder = Temp::new();
    let mut data = Vec::new();
    let mut args = Vec::new();
    for label in ["ES.TITLE.INIT", "ES.TITLE.LOOP", "", "SYSTEM_START"] {
        let (kind, value) = if label.is_empty() {
            (0, b"example".to_vec())
        } else {
            (
                3,
                [
                    b"M".as_slice(),
                    &((label.len() + 2) as u16).to_le_bytes(),
                    b"\"",
                    label.as_bytes(),
                    b"\"",
                ]
                .concat(),
            )
        };
        args.push((kind, value.len() as u32, data.len() as u32));
        data.extend(value);
    }
    let main = script(
        &[
            [0, 1, 0, 0],
            [0, 1, 0, 0],
            [1, 0, 0, 0],
            [2, 0, 0, 0],
            [2, 0, 0, 0],
            [3, 1, 0, 0],
            [4, 1, 0, 0],
        ],
        &args,
        &data,
    );
    run_bundle(
        &folder.0,
        481,
        5,
        b"GOSUB\0\x01#\0\x02\0WAIT\0\0RETURN\0\0WORD\0\x01\0\x03\0GO\0\x01#\0\x02\0",
        &[
            ("SYSTEM_START", 0),
            ("ES.TITLE.INIT", 3),
            ("ES.TITLE.LOOP", 4),
            ("ES.TITLE.BTN.START.ON", 5),
        ],
        &[0, 0],
        main,
    );
    let output = scan(&folder.0, &["--idle-limit", "30", "--max-lines", "3"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(stderr.contains("1 dialogue records, 1 choices"), "{stderr}");
    assert!(
        stderr.contains("scan returned to title after dialogue"),
        "{stderr}"
    );
    assert!(
        stderr.contains("stopped: choice awaiting input"),
        "{stderr}"
    );
}

#[test]
fn scan_preserves_the_idle_limit_and_rejects_explicit_choices() {
    let folder = Temp::new();
    loop_bundle(&folder.0, None, None);
    let output = scan(&folder.0, &["--idle-limit", "50"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("ran 50 instructions without dialogue or a choice"),
        "{stderr}"
    );
    assert!(
        stderr.contains("last instruction: yst00001.ybn:"),
        "{stderr}"
    );
    let output = scan(&folder.0, &["--choices", "2"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("--scan cannot be combined with --choices")
    );
}
