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
fn cgact_text_requires_a_string_before_continuing_to_copy() {
    for version in [247, 290, 481, 500, 555] {
        let mut bench = Bench::new(version);
        bench.put("a", 0, [61, 113, 191, 255]);
        bench.put("b", 0, [11, 23, 47, 255]);
        let old = snapshot(&mut bench, "b");
        let result = bench.run(
            b"CGACT",
            &[("ID", "a"), ("ID2", "b")],
            &[("TEXT", 0), ("COPY", 1)],
        );
        assert!(result.is_err(), "{version}");
        assert_eq!(snapshot(&mut bench, "b"), old, "{version}");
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
