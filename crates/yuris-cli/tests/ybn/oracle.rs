use super::*;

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
