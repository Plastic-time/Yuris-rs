use super::*;

#[test]
fn runtime_calendar_has_current_and_startup_local_date_fields() {
    let folder = Temp::new();
    let table = b"_\0\x01\0\0\0END\0\0";
    let mut code = vec![[0, 1, 0, 0]; 16];
    code.push([1, 0, 0, 0]);
    let mut data = Vec::new();
    let mut args = Vec::new();
    for row in 0..2 {
        for field in 0..8 {
            let value = [
                b'V', 3, 0, b'@', 0, 0, b'B', 1, 0, row, b'B', 1, 0, field, b',', 0, 0, b')', 1, 0,
                0,
            ];
            args.push((0, 1, value.len() as u32, data.len() as u32));
            data.extend(value);
        }
    }
    let mut main = script_with_arguments(&code, args.into_iter(), &data);
    main[4..8].copy_from_slice(&555u32.to_le_bytes());
    let mut variables = vec![1, 0, 1, 0, 0, 0, 0, 0, 1, 2];
    variables.extend(2u32.to_le_bytes());
    variables.extend(8u32.to_le_bytes());
    variables.extend(0i64.to_le_bytes());
    run_bundle(
        &folder.0,
        555,
        2,
        table,
        &[("SYSTEM_START", 0)],
        &variables,
        main,
    );
    let output = success(
        Command::new(env!("CARGO_BIN_EXE_yuris"))
            .arg("run")
            .arg(&folder.0)
            .output()
            .unwrap(),
    );
    let values: Vec<i64> = output.lines().map(|line| line.parse().unwrap()).collect();
    assert_eq!(values.len(), 16);
    for fields in values.as_chunks::<8>().0 {
        assert!((2000..=9999).contains(&fields[0]), "{fields:?}");
        assert!((1..=12).contains(&fields[1]), "{fields:?}");
        assert!((1..=31).contains(&fields[2]), "{fields:?}");
        assert!((0..=6).contains(&fields[3]), "{fields:?}");
        assert!((0..=23).contains(&fields[4]), "{fields:?}");
        assert!((0..=59).contains(&fields[5]), "{fields:?}");
        assert!((0..=60).contains(&fields[6]), "{fields:?}");
        assert!((0..=999).contains(&fields[7]), "{fields:?}");
    }
}
