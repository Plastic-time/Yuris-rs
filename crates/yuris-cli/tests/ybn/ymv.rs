use super::c3::Fixture;
use super::success;

#[path = "../../../yuris-host/tests/support/ymv.rs"]
mod support;

fn integer(value: i64) -> Vec<u8> {
    [b"L\x08\0".as_slice(), &value.to_le_bytes()].concat()
}

fn string(value: &str) -> Vec<u8> {
    [
        b"M".as_slice(),
        &((value.len() + 2) as u16).to_le_bytes(),
        b"\"",
        value.as_bytes(),
        b"\"",
    ]
    .concat()
}

fn output() -> Vec<u8> {
    b"H\x03\0@\xe8\x03".to_vec()
}

fn fixture() -> Fixture {
    let mut fixture = Fixture::default();
    fixture.binary = std::env::var_os("YURIS_TEST_YMV_BASELINE").map(Into::into);
    fixture.argument_flags.extend([
        ("YMV", "IDNO", 1),
        ("YMVEND", "IDNO", 1),
        ("YMVINFO", "IDNO", 1),
        ("YMVINFO", "NUM", 3),
        ("YMVINFO", "SX", 3),
        ("YMVINFO", "SY", 3),
        ("YMVINFO", "FPS", 3),
        ("CG", "IDNO", 1),
    ]);
    let color0 = support::jpeg((7, 5), &[33, 97, 171]);
    let color1 = support::jpeg((7, 5), &[203, 51, 87]);
    let alpha = support::jpeg((7, 5), &[255]);
    fixture.assets.push((
        "clip.ymv".into(),
        support::movie(1, &[(color0, alpha.clone()), (color1, alpha)]),
    ));
    fixture.emit("SYSTEM", &[("SX", integer(17)), ("SY", integer(11))]);
    fixture.emit(
        "CG",
        &[
            ("ID", string("plane")),
            ("FILE", string("")),
            ("SX", integer(1)),
            ("SY", integer(1)),
            ("X", integer(2)),
            ("Y", integer(1)),
        ],
    );
    fixture
}

fn query(vm: &mut Fixture, command: &'static str, fields: &[(&'static str, Vec<u8>)]) {
    let mut fields = fields.to_vec();
    fields.push(("LET", output()));
    vm.emit(command, &fields);
    vm.emit("_", &[("", output())]);
}

#[test]
fn ymv_queries_use_header_metadata_and_native_presence_priority() {
    for version in [481, 500, 555] {
        let mut vm = fixture();
        vm.emit(
            "YMV",
            &[("ID", string("plane")), ("FILE", string("clip.ymv"))],
        );
        for selector in ["NUM", "SX", "SY", "FPS"] {
            query(
                &mut vm,
                "YMVINFO",
                &[("ID", string("plane")), (selector, integer(0))],
            );
        }
        query(
            &mut vm,
            "YMVINFO",
            &[
                ("ID", string("plane")),
                ("FPS", integer(1)),
                ("SY", integer(1)),
                ("SX", integer(1)),
                ("NUM", integer(1)),
            ],
        );
        query(
            &mut vm,
            "CGINFO",
            &[("ID", string("plane")), ("SX", integer(1))],
        );
        vm.emit("YMV", &[("ID", string("plane")), ("FRAME", integer(0))]);
        query(
            &mut vm,
            "CGINFO",
            &[("ID", string("plane")), ("SX", integer(1))],
        );
        query(
            &mut vm,
            "CGINFO",
            &[("ID", string("plane")), ("SY", integer(1))],
        );
        let (result, _) = vm.execute_version(version, false);
        assert_eq!(success(result), "2\n9\n3\n31\n2\n1\n7\n5\n", "{version}");
    }
}

#[test]
fn ymv_render_clamps_low_dword_frames_and_end_keeps_pixels_and_attributes() {
    for version in [481, 500, 555] {
        for (frame, expected) in [
            (-17, [33, 97, 171, 255]),
            (0x1_0000_0000, [33, 97, 171, 255]),
            (99, [203, 51, 87, 255]),
            (0x1_0000_0001, [203, 51, 87, 255]),
        ] {
            let mut vm = fixture();
            vm.emit(
                "YMV",
                &[
                    ("FRAME", integer(frame)),
                    ("FILE", string("clip.ymv")),
                    ("ID", string("plane")),
                ],
            );
            let end = if version == 500 {
                vec![]
            } else {
                vec![("ID", string("plane"))]
            };
            vm.emit("YMVEND", &end);
            let (result, pixels) = vm.execute_version(version, true);
            let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
            assert!(
                result.status.success(),
                "version {version}, frame {frame}: {stderr}"
            );
            success(result);
            let pixels = pixels.unwrap();
            assert_eq!(pixels.get_pixel(2, 1).0, expected, "{version} {frame}");
            // With an odd canvas stride the first pixel is scalar and this
            // last pixel uses 500's packed row, whose 255/256 weight differs.
            let packed = if version == 500 {
                [expected[0] - 1, expected[1] - 1, expected[2] - 1, 255]
            } else {
                expected
            };
            assert_eq!(pixels.get_pixel(8, 5).0, packed);
            for (x, y) in [(0, 0), (1, 1), (9, 5), (2, 6)] {
                assert_eq!(pixels.get_pixel(x, y).0, [0, 0, 0, 255]);
            }
            assert!(!stderr.contains("stubbed YMV"), "{stderr}");
        }
    }
}

#[test]
fn ymv_end_query_metadata_differs_between_global_and_attached_sources() {
    for version in [481, 500, 555] {
        let mut vm = fixture();
        vm.emit(
            "YMV",
            &[("ID", string("plane")), ("FILE", string("clip.ymv"))],
        );
        let end = if version == 500 {
            vec![]
        } else {
            vec![("ID", string("plane"))]
        };
        vm.emit("YMVEND", &end);
        for selector in ["NUM", "SX", "SY", "FPS"] {
            query(
                &mut vm,
                "YMVINFO",
                &[("ID", string("plane")), (selector, integer(0))],
            );
        }
        let (result, _) = vm.execute_version(version, false);
        let expected = if version == 500 {
            "0\n9\n3\n31\n"
        } else {
            "0\n0\n0\n0\n"
        };
        assert_eq!(success(result), expected, "{version}");
    }
}

#[test]
fn ymv_invalid_guards_run_before_loading_and_missing_ids_are_diagnostics() {
    for version in [481, 555] {
        let mut vm = fixture();
        vm.emit(
            "YMV",
            &[("ID", string("missing")), ("FILE", string("clip.ymv"))],
        );
        let (result, _) = vm.execute_version(version, false);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("existing CG"));
        let mut vm = fixture();
        vm.emit(
            "YMV",
            &[
                ("FILE", string("absent.ymv")),
                ("ID", string("plane")),
                ("IDNO", integer(-1)),
            ],
        );
        let (result, _) = vm.execute_version(version, false);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("YMV operand range"));
    }
}

#[test]
fn ymv_numbered_zero_matches_literal_suffix_in_text_and_render_hosts() {
    for version in [481, 555] {
        for render in [false, true] {
            let mut vm = fixture();
            vm.emit(
                "CG",
                &[
                    ("ID", string("plane")),
                    ("IDNO", integer(0)),
                    ("FILE", string("")),
                ],
            );
            vm.emit(
                "YMV",
                &[
                    ("ID", string("plane")),
                    ("IDNO", integer(0)),
                    ("FILE", string("clip.ymv")),
                    ("FRAME", integer(1)),
                ],
            );
            query(
                &mut vm,
                "YMVINFO",
                &[("ID", string("plane.0")), ("NUM", integer(0))],
            );
            query(
                &mut vm,
                "YMVINFO",
                &[("ID", string("plane")), ("NUM", integer(0))],
            );
            let (result, pixels) = vm.execute_version(version, render);
            let output = success(result);
            if render {
                assert_eq!(pixels.unwrap().get_pixel(0, 0).0, [203, 51, 87, 255]);
            } else {
                assert_eq!(output, "2\n0\n", "{version}");
            }
        }
    }
}

#[test]
fn ymv_requires_an_image_rather_than_an_existing_group() {
    for version in [481, 500, 555] {
        for render in [false, true] {
            let mut vm = fixture();
            vm.emit(
                "CG",
                &[
                    ("ID", string("set/")),
                    ("SX", integer(17)),
                    ("SY", integer(11)),
                ],
            );
            vm.emit(
                "YMV",
                &[("ID", string("set/")), ("FILE", string("clip.ymv"))],
            );
            let (result, _) = vm.execute_version(version, render);
            assert!(!result.status.success());
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("existing CG"),
                "{version} {render}"
            );
        }
    }
}

#[test]
fn ymv_missing_files_stop_before_the_next_command_even_when_error_is_disabled() {
    for version in [481, 500, 555] {
        for render in [false, true] {
            for flag in [0, 1, 255] {
                let mut vm = fixture();
                vm.argument_flags.push(("ERROR", "COM_YMV", 3));
                vm.emit("ERROR", &[("COM_YMV", integer(flag))]);
                vm.emit(
                    "YMV",
                    &[
                        ("ID", string("plane")),
                        ("FILE", string("absent.ymv")),
                        ("FRAME", integer(1)),
                    ],
                );
                vm.emit("_", &[("", string("must not run"))]);
                let (result, _) = vm.execute_version(version, render);
                let stderr = String::from_utf8_lossy(&result.stderr);
                assert!(!result.status.success(), "{version} {render} {flag}");
                assert!(stderr.contains("was not found"), "{stderr}");
                assert!(result.stdout.is_empty(), "{version} {render} {flag}");
            }
        }
    }
}

fn named(id: &str, number: Option<i64>) -> Vec<(&'static str, Vec<u8>)> {
    let mut fields = vec![("ID", string(id))];
    if let Some(number) = number {
        fields.push(("IDNO", integer(number)));
    }
    fields
}

#[test]
fn ymv_main_window_aliases_resolve_before_text_and_graphical_lookup() {
    for version in [481, 555] {
        for (create, load) in [(":/W0/plane", "plane"), ("plane", ":/W0/plane")] {
            for number in [None, Some(0)] {
                for render in [false, true] {
                    let mut vm = fixture();
                    vm.emit("CGEND", &[("ID", string("plane"))]);
                    let mut fields = named(create, number);
                    fields.push(("FILE", string("")));
                    vm.emit("CG", &fields);
                    let mut fields = named(load, number);
                    fields.push(("FILE", string("clip.ymv")));
                    vm.emit("YMV", &fields);
                    let mut fields = named(load, number);
                    fields.extend([("NUM", integer(1)), ("LET", output())]);
                    vm.emit("YMVINFO", &fields);
                    if render {
                        vm.emit("SYSTEM", &[("SX", output()), ("SY", integer(1))]);
                    } else {
                        vm.emit("_", &[("", output())]);
                    }
                    let (result, pixels) = vm.execute_version(version, render);
                    let actual = success(result);
                    if render {
                        assert_eq!(pixels.unwrap().dimensions(), (2, 1));
                    } else {
                        assert_eq!(actual, "2\n");
                    }
                }
            }
        }
    }
}
