use super::*;

fn math(version: u32, operation: &str, lhs: u64, rhs: u64, kind: u8) -> String {
    let folder = Temp::new();
    let mut table = b"MATH\0\x04SET\0\0\0SET2\0\0\0".to_vec();
    table.extend(operation.as_bytes());
    table.extend(b"\0\0\0LET\0\0\0_\0\x01\0\0\0END\0\0");
    let mut variables = vec![1, 0, 1];
    if matches!(version, 481 | 555) {
        variables.push(0);
    }
    variables.extend([0, 0, 0xe8, 3, kind, 0]);
    variables.extend([0; 8]);
    let mut data = Vec::new();
    let mut args = Vec::new();
    for (id, value_type, value) in [
        (0, 2, [b"F\x08\0".as_slice(), &lhs.to_le_bytes()].concat()),
        (1, 2, [b"F\x08\0".as_slice(), &rhs.to_le_bytes()].concat()),
        (2, 1, b"B\x01\0\x01".to_vec()),
        (3, 1, b"H\x03\0@\xe8\x03".to_vec()),
        (0, kind, b"H\x03\0@\xe8\x03".to_vec()),
    ] {
        args.push((id, value_type, value.len() as u32, data.len() as u32));
        data.extend(value);
    }
    let code = [[0, 4], [1, 1], [2, 0]];
    let main = if version < 300 {
        inline_script(version, &code, args, &data).0
    } else {
        let code: Vec<_> = code.iter().map(|&[op, n]| [op, n, 0, 0]).collect();
        let mut main = script_with_arguments(&code, args.into_iter(), &data);
        main[4..8].copy_from_slice(&version.to_le_bytes());
        main
    };
    run_bundle(
        &folder.0,
        version,
        3,
        &table,
        &[("SYSTEM_START", 0)],
        &variables,
        main,
    );
    success(
        Command::new(env!("CARGO_BIN_EXE_yuris"))
            .arg("run")
            .arg(&folder.0)
            .output()
            .unwrap(),
    )
}

#[test]
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
fn hardware_math_atan_keeps_the_unspilled_result_for_integer_destinations() {
    let results: Vec<_> = [247, 290, 481, 500, 555]
        .map(|version| {
            (
                version,
                math(version, "ATAN2", 0x3ff8_eb24_5cbe_e3a5, 1.0f64.to_bits(), 1),
            )
        })
        .into();
    assert!(
        results.iter().all(|(_, value)| value == "0\n"),
        "{results:?}"
    );
}

#[test]
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
fn hardware_math_sin_keeps_the_wide_result_except_for_the_native_24_bit_return() {
    let results: Vec<_> = [247, 290, 481, 500, 555]
        .map(|version| (version, math(version, "SIN", 0x3ff9_21fb_5544_2d18, 0, 1)))
        .into();
    assert!(
        results
            .iter()
            .all(|(version, value)| value == if *version == 500 { "1\n" } else { "0\n" }),
        "{results:?}"
    );
}

#[test]
fn hardware_math_float_destinations_still_receive_the_rounded_double() {
    for version in [247, 290, 481, 500, 555] {
        assert_eq!(
            math(version, "ATAN2", 0x3ff8_eb24_5cbe_e3a5, 1.0f64.to_bits(), 2),
            "1\n",
            "version {version}"
        );
    }
}
