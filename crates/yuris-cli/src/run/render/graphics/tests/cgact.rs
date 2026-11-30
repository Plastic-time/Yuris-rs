#![cfg(windows)]

use super::*;

fn snapshot(bench: &mut Bench, name: &str) -> Vec<u8> {
    bench
        .layer(name)
        .bitmap
        .clone()
        .unwrap()
        .pixels_mut()
        .unwrap()
        .as_raw()
        .to_vec()
}

#[test]
fn cgact_an_operation_without_a_worker_is_reported() {
    for (version, operation) in [(247, "MONO"), (481, "SEPIA"), (555, "RASTER")] {
        let mut bench = Bench::new(version);
        bench.put("a", 0, [61, 113, 191, 255]);
        bench
            .run(b"CGACT", &[("ID", "a")], &[(operation, 1)])
            .unwrap();
        let name = format!("CGACT {operation} is not implemented");
        assert!(
            bench.stubs().iter().any(|stub| stub.contains(&name)),
            "{version} {:?}",
            bench.stubs()
        );
    }
}

#[test]
fn cgact_switches_outside_zero_and_one_stop_before_any_operation() {
    for (version, operation) in [
        (290, "TRANSITION"),
        (481, "TRANSITION2"),
        (481, "BLUR5"),
        (555, "BLUR5"),
    ] {
        for value in [-1, 2] {
            let mut bench = Bench::new(version);
            bench.put("a", 0, [61, 113, 191, 255]);
            bench.put("b", 0, [11, 23, 47, 255]);
            let before = snapshot(&mut bench, "b");
            let result = bench.run(
                b"CGACT",
                &[("ID", "a"), ("ID2", "b")],
                &[(operation, value), ("COPY", 1)],
            );
            assert!(result.is_err(), "{version} {operation} {value}");
            assert_eq!(snapshot(&mut bench, "b"), before, "{version} {operation}");
        }
    }
}

#[test]
fn cgact_the_old_builds_name_a_destination_by_its_number_alone() {
    for version in [247, 290] {
        let mut bench = Bench::new(version);
        bench.put("a", 0, [61, 113, 191, 255]);
        bench.put(".3", 0, [11, 23, 47, 255]);
        bench
            .run(b"CGACT", &[("ID", "a")], &[("NO2", 3), ("COPY", 1)])
            .unwrap();
        assert_eq!(bench.row(".3", 0), [[61, 113, 191, 255]; 2], "{version}");
    }
}

#[test]
fn cgact_a_font_bank_outside_the_eight_is_an_error() {
    for version in [481, 500, 555] {
        for bank in [-1, 8, i64::MAX] {
            let mut bench = Bench::new(version);
            bench.put("a", 0, [61, 113, 191, 255]);
            let result = bench.run(b"CGACT", &[("ID", "a")], &[("BNO", bank)]);
            assert!(result.is_err(), "{version} {bank}");
        }
    }
}

#[test]
fn cgact_text_without_a_string_skips_the_later_operations() {
    for version in [247, 290, 481, 500, 555] {
        let mut bench = Bench::new(version);
        bench.put("a", 0, [61, 113, 191, 255]);
        bench.put("b", 0, [11, 23, 47, 255]);
        let old = snapshot(&mut bench, "b");
        bench
            .run(
                b"CGACT",
                &[("ID", "a"), ("ID2", "b")],
                &[("TEXT", 0), ("COPY", 1)],
            )
            .unwrap();
        assert_eq!(snapshot(&mut bench, "b"), old, "{version}");
        assert!(
            bench.stubs().iter().any(|stub| stub.contains("SETSTR")),
            "{version}"
        );
        // The 247 engine opens the alpha plane before it reads SETSTR.
        bench.layer("a").bitmap = Some(Bitmap::with_native_alpha(Pixels::new(2, 1), false));
        bench.run(b"CGACT", &[("ID", "a")], &[("TEXT", 0)]).unwrap();
        let alpha = bench.layer("a").bitmap.as_ref().unwrap().has_alpha();
        assert_eq!(alpha, version == 247);
    }
}

#[test]
fn cgact_without_its_image_does_nothing() {
    for version in [247, 290, 481, 500, 555] {
        for operation in ["TEXT", "SWAP", "COPY", "SIZE", "SET"] {
            for names in [&[][..], &[("ID2", "b")], &[("ID2", "g/")]] {
                let mut bench = Bench::new(version);
                let names = [&[("ID", "missing")], names].concat();
                bench.run(b"CGACT", &names, &[(operation, 1)]).unwrap();
                for name in ["missing", "b", "g/"] {
                    assert!(bench.graphics.scene.get(name, 0).is_none(), "{version}");
                }
            }
        }
    }
}

#[test]
fn cgact_creates_the_images_it_names() {
    for version in [247, 290, 481, 500, 555] {
        let legacy = matches!(version, 247 | 290);
        let mut bench = Bench::new(version);
        bench.put("a", 0, [61, 113, 191, 255]);
        bench
            .run(b"CGACT", &[("ID", "a"), ("ID4", "d")], &[("TEXT", 1)])
            .unwrap();
        assert!(bench.graphics.scene.get("d", 0).is_some(), "{version}");
        let empty = bench.graphics.scene.get("", 0).is_some();
        assert_eq!(empty, !legacy, "{version}");
        // The empty name is then also the destination.
        let names = [("ID", "a"), ("ID3", "d")];
        let copied = bench.run(b"CGACT", &names, &[("COPY", 1)]);
        assert_eq!(copied.is_ok(), !legacy, "{version}");
        if !legacy {
            assert_eq!(bench.row("", 0), [[61, 113, 191, 255]; 2], "{version}");
        }
        for field in ["ID2", "ID3", "ID4"] {
            let names = [("ID", "a"), (field, "g/")];
            assert!(bench.run(b"CGACT", &names, &[]).is_err(), "{version}");
        }
        for operation in ["COPY", "COPY2", "SWAP", "SWAP2"] {
            let result = bench.run(b"CGACT", &[("ID", "a")], &[(operation, 1)]);
            assert!(result.is_err(), "{version} {operation}");
        }
    }
}

#[cfg(windows)]
#[test]
fn cgact_text_draws_before_later_copy_and_swap_operations() {
    for version in [247, 290, 481, 500, 555] {
        for operation in ["COPY", "COPY2", "SWAP", "SWAP2"] {
            for text in ["", "A"] {
                let setup = || {
                    let mut bench = Bench::new(version);
                    bench
                        .run(
                            b"FONT",
                            &[("NAME", "Arial")],
                            &[("SIZE", 8), ("COLOR", 0xffffff)],
                        )
                        .unwrap();
                    for (name, color) in [("a", 0x203040), ("b", 0x080c10)] {
                        bench
                            .cg(&[("ID", name), ("FILE", "")], &[("SX", 16), ("SY", 16)])
                            .unwrap();
                        bench
                            .run(
                                b"CGACT",
                                &[("ID", name)],
                                &[("RECTPAINT", 1), ("SET", color)],
                            )
                            .unwrap();
                    }
                    bench
                };
                let mut combined = setup();
                let mut separate = setup();
                combined
                    .run(
                        b"CGACT",
                        &[("ID", "a"), ("ID2", "b"), ("SETSTR", text)],
                        &[("TEXT", 1), (operation, 1)],
                    )
                    .unwrap();
                separate
                    .run(b"CGACT", &[("ID", "a"), ("SETSTR", text)], &[("TEXT", 1)])
                    .unwrap();
                separate
                    .run(b"CGACT", &[("ID", "a"), ("ID2", "b")], &[(operation, 1)])
                    .unwrap();
                for name in ["a", "b"] {
                    assert_eq!(
                        snapshot(&mut combined, name),
                        snapshot(&mut separate, name),
                        "{version} {operation} {text:?} {name}"
                    );
                }
            }
        }
    }
}
