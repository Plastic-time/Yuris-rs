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

#[test]
fn ymv_takes_its_file_from_the_archive_first_only_in_555() {
    for version in [481, 500, 555] {
        for packed in [false, true] {
            let mut vm = fixture();
            let loose = vm.assets[0].1.clone();
            vm.assets.push(("ysbin/clip.ymv".into(), loose));
            if packed {
                let one = support::movie(0, &[(support::jpeg((7, 5), &[73]), vec![])]);
                vm.packed.push(("clip.ymv", one));
            }
            vm.emit(
                "YMV",
                &[("ID", string("plane")), ("FILE", string("ysbin/clip.ymv"))],
            );
            query(
                &mut vm,
                "YMVINFO",
                &[("ID", string("plane")), ("NUM", integer(1))],
            );
            let (result, _) = vm.execute_version(version, false);
            let frames = if packed && version == 555 { 1 } else { 2 };
            assert_eq!(success(result), format!("{frames}\n"), "{version}");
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
fn ymv_swap_moves_text_and_graphical_sources_with_native_copy_priority() {
    for version in [481, 555] {
        for (source_number, destination_number) in [(None, None), (Some(0), Some(2))] {
            for operation in ["SWAP", "SWAP2", "COPY"] {
                for render in [false, true] {
                    let mut vm = fixture();
                    vm.argument_flags
                        .extend([("CGACT", "IDNO", 1), ("CGACT", "IDNO2", 1)]);
                    vm.assets.push((
                        "short.ymv".into(),
                        support::movie(0, &[(support::jpeg((7, 5), &[73]), vec![])]),
                    ));
                    for (id, number, file) in [
                        ("plane", source_number, "clip.ymv"),
                        ("other", destination_number, "short.ymv"),
                    ] {
                        let mut fields = named(id, number);
                        fields.push(("FILE", string("")));
                        vm.emit("CG", &fields);
                        let mut fields = named(id, number);
                        fields.push(("FILE", string(file)));
                        vm.emit("YMV", &fields);
                    }
                    let mut fields = named("plane", source_number);
                    fields.extend([("ID2", string("other")), (operation, integer(1))]);
                    if let Some(number) = destination_number {
                        fields.push(("IDNO2", integer(number)));
                    }
                    if operation == "COPY" {
                        fields.push(("SWAP", integer(1)));
                    }
                    vm.emit("CGACT", &fields);
                    for (id, number, dimension) in [
                        ("plane", source_number, "SX"),
                        ("other", destination_number, "SY"),
                    ] {
                        let mut fields = named(id, number);
                        fields.extend([("NUM", integer(1)), ("LET", output())]);
                        vm.emit("YMVINFO", &fields);
                        if render {
                            vm.emit("SYSTEM", &[(dimension, output())]);
                        } else {
                            vm.emit("_", &[("", output())]);
                        }
                    }
                    let (result, pixels) = vm.execute_version(version, render);
                    let expected = if operation == "COPY" { (2, 1) } else { (1, 2) };
                    let actual = success(result);
                    if render {
                        assert_eq!(pixels.unwrap().dimensions(), expected);
                    } else {
                        assert_eq!(actual, format!("{}\n{}\n", expected.0, expected.1));
                    }
                }
            }
        }
    }
}

#[test]
fn ymv_swap_flags_are_guarded_even_when_copy_would_take_priority() {
    for version in [481, 555] {
        for render in [false, true] {
            for field in ["SWAP", "SWAP2"] {
                for copy in [false, true] {
                    let mut vm = fixture();
                    vm.argument_flags
                        .extend([("CGACT", "SWAP", 3), ("CGACT", "SWAP2", 3)]);
                    let mut fields = vec![
                        ("ID", string("plane")),
                        ("ID2", string("other")),
                        (field, integer(2)),
                    ];
                    if copy {
                        fields.push(("COPY", integer(1)));
                    }
                    vm.emit("CGACT", &fields);
                    let (result, _) = vm.execute_version(version, render);
                    assert!(!result.status.success(), "{version} {field} COPY={copy}");
                    assert!(String::from_utf8_lossy(&result.stderr).contains("CGACT"));
                }
            }
        }
    }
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

fn nested_swap(source: &str, destination: &str, version: u32, render: bool) {
    let mut vm = fixture();
    vm.emit("CG", &[("ID", string(source)), ("FILE", string(""))]);
    vm.emit(
        "YMV",
        &[("ID", string(source)), ("FILE", string("clip.ymv"))],
    );
    vm.emit(
        "CGACT",
        &[
            ("ID", string(source)),
            ("ID2", string(destination)),
            ("SWAP", integer(1)),
        ],
    );
    vm.emit(
        "YMVINFO",
        &[
            ("ID", string(destination)),
            ("NUM", integer(1)),
            ("LET", output()),
        ],
    );
    if render {
        vm.emit("SYSTEM", &[("SX", output()), ("SY", integer(1))]);
    } else {
        vm.emit("_", &[("", output())]);
        query(
            &mut vm,
            "YMVINFO",
            &[("ID", string(source)), ("NUM", integer(1))],
        );
    }
    let (result, pixels) = vm.execute_version(version, render);
    let actual = success(result);
    if render {
        assert_eq!(pixels.unwrap().dimensions(), (2, 1));
    } else {
        assert_eq!(actual, "2\n0\n");
    }
}

#[test]
fn ymv_nested_destination_prefix_is_resolved_once_without_panicking() {
    for version in [481, 555] {
        for render in [false, true] {
            nested_swap("source", ":/W0/:/W0/new", version, render);
        }
    }
}

#[test]
fn ymv_nested_source_prefix_is_not_resolved_again_as_a_storage_key() {
    for version in [481, 555] {
        for render in [false, true] {
            for destination in ["new", ":/W0/:/W0/new"] {
                nested_swap(":/W0/:/W0/source", destination, version, render);
            }
        }
    }
}

#[test]
fn ymv_cgact_earlier_native_terminals_prevent_swapping_sources() {
    for version in [481, 555] {
        for first in ["SIZE", "TRANSITION", "TRANSITION2"] {
            for swap in ["SWAP", "SWAP2"] {
                for value in [0, 1, 0x1_0000_0001, i64::MIN] {
                    for render in [false, true] {
                        let mut vm = fixture();
                        vm.argument_flags.extend([
                            ("CGACT", first, if first == "SIZE" { 5 } else { 3 }),
                            ("CGACT", swap, 3),
                        ]);
                        vm.assets.push((
                            "short.ymv".into(),
                            support::movie(0, &[(support::jpeg((1, 1), &[73]), vec![])]),
                        ));
                        for id in ["other", "third", "fourth"] {
                            vm.emit("CG", &[("ID", string(id)), ("FILE", string(""))]);
                        }
                        for (id, file) in [("plane", "clip.ymv"), ("other", "short.ymv")] {
                            vm.emit("YMV", &[("ID", string(id)), ("FILE", string(file))]);
                        }
                        vm.emit(
                            "CGACT",
                            &[
                                ("ID", string("plane")),
                                ("ID2", string("other")),
                                ("ID3", string("third")),
                                ("ID4", string("fourth")),
                                (first, integer(value)),
                                (swap, integer(1)),
                                ("SX", integer(2)),
                                ("SY", integer(2)),
                                ("SET", integer(0)),
                            ],
                        );
                        for (id, dimension) in [("plane", "SX"), ("other", "SY")] {
                            vm.emit(
                                "YMVINFO",
                                &[("ID", string(id)), ("NUM", integer(1)), ("LET", output())],
                            );
                            if render {
                                vm.emit("SYSTEM", &[(dimension, output())]);
                            } else {
                                vm.emit("_", &[("", output())]);
                            }
                        }
                        let (result, pixels) = vm.execute_version(version, render);
                        let actual = success(result);
                        if render {
                            assert_eq!(
                                pixels.unwrap().dimensions(),
                                (2, 1),
                                "{version} {first} {swap}"
                            );
                        } else {
                            assert_eq!(actual, "2\n1\n", "{version} {first} {swap}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn ymv_a_copied_image_takes_a_movie_and_a_missing_source_makes_none() {
    for version in [481, 555] {
        for (id, id2) in [("plane", "new"), ("new", "other")] {
            let mut vm = fixture();
            vm.emit(
                "CGACT",
                &[
                    ("ID", string(id)),
                    ("ID2", string(id2)),
                    ("COPY", integer(1)),
                ],
            );
            vm.emit(
                "YMV",
                &[("ID", string("new")), ("FILE", string("clip.ymv"))],
            );
            let (result, _) = vm.execute_version(version, false);
            assert_eq!(result.status.success(), id == "plane", "{version}");
        }
    }
}

#[test]
fn ymv_one_trailing_separator_still_names_the_image() {
    for version in [481, 500, 555] {
        for render in [false, true] {
            for (id, found) in [("plane/", true), ("plane//", false)] {
                let mut vm = fixture();
                vm.emit("YMV", &[("ID", string(id)), ("FILE", string("clip.ymv"))]);
                let (result, _) = vm.execute_version(version, render);
                assert_eq!(result.status.success(), found, "{version} {render} {id}");
            }
        }
    }
}

#[test]
fn cgact_stops_at_text_without_a_string_and_keeps_the_bank() {
    for version in [481, 500, 555] {
        for render in [false, true] {
            // What FONT writes next, with the bank it names or is left with.
            let probe = |id: &str, font: bool, copy: bool, bank: Option<i64>| {
                let mut vm = fixture();
                for (bank, color) in [(0, 11), (1, 23)] {
                    vm.emit("FONT", &[("BNO", integer(bank)), ("COLOR", integer(color))]);
                }
                let mut fields = vec![
                    ("ID", string(id)),
                    ("ID2", string("other")),
                    ("BNO", integer(1)),
                    ("TEXT", integer(1)),
                ];
                fields.extend(copy.then(|| ("COPY", integer(1))));
                vm.emit("CGACT", &fields);
                if font {
                    vm.emit("FONT", &[("SPACE", integer(0))]);
                }
                let mut fields = vec![("COLOR", integer(37))];
                fields.extend(bank.map(|bank| ("BNO", integer(bank))));
                vm.emit("FONT", &fields);
                // Bank 0 keeps its color unless the FONT above chose it.
                vm.emit("FONTINFO", &[("COLOR", integer(1)), ("LET", output())]);
                if render {
                    vm.emit("SYSTEM", &[("SX", output()), ("SY", integer(1))]);
                } else {
                    vm.emit("_", &[("", output())]);
                }
                let (result, pixels) = vm.execute_version(version, render);
                (success(result), pixels.map(|pixels| pixels.dimensions()))
            };
            let [first, second] = [0, 1].map(|bank| probe("plane", false, true, Some(bank)));
            assert_ne!(first, second, "{version} {render}");
            for (id, font, expected) in [
                ("plane", false, &second),
                // A successful FONT selects bank 0 again.
                ("plane", true, &first),
                // CGACT does nothing without its image.
                ("missing", false, &first),
            ] {
                for copy in [false, true] {
                    assert_eq!(
                        &probe(id, font, copy, None),
                        expected,
                        "{version} {render} {id} {font} {copy}"
                    );
                }
            }
        }
    }
}

#[test]
fn cgact_font_bank_survives_terminal_operations_and_resets_on_default_exit() {
    for version in [481, 500, 555] {
        for action in ["terminal", "default", "earlier"] {
            for render in [false, true] {
                let probe = |explicit| {
                    let mut vm = fixture();
                    vm.emit("CG", &[("ID", string("other")), ("FILE", string(""))]);
                    for (bank, color) in [(0, 11), (1, 23)] {
                        vm.emit("FONT", &[("BNO", integer(bank)), ("COLOR", integer(color))]);
                    }
                    if action == "default" {
                        vm.emit("CGACT", &[("ID", string("plane")), ("BNO", integer(1))]);
                    } else {
                        vm.emit(
                            "CGACT",
                            &[
                                ("ID", string("plane")),
                                ("ID2", string("other")),
                                ("BNO", integer(1)),
                                ("COPY", integer(1)),
                            ],
                        );
                        if action == "earlier" {
                            vm.emit(
                                "CGACT",
                                &[
                                    ("ID", string("plane")),
                                    ("ID2", string("other")),
                                    ("BNO", integer(0)),
                                    ("SIZE", integer(1)),
                                    ("SX", integer(2)),
                                    ("SY", integer(2)),
                                ],
                            );
                        }
                    }
                    let mut fields = vec![("COLOR", integer(37))];
                    if explicit {
                        fields.push(("BNO", integer(i64::from(action != "default"))));
                    }
                    vm.emit("FONT", &fields);
                    vm.emit("FONTINFO", &[("COLOR", integer(1)), ("LET", output())]);
                    if render {
                        vm.emit("SYSTEM", &[("SX", output()), ("SY", integer(1))]);
                    } else {
                        vm.emit("_", &[("", output())]);
                    }
                    let (result, pixels) = vm.execute_version(version, render);
                    (success(result), pixels.map(|pixels| pixels.dimensions()))
                };
                // Native FONT without BNO uses the bank left by CGACT. An
                // explicit bank is the reference, independent of which FONTINFO
                // numeric properties read the shared renderer object.
                assert_eq!(
                    probe(false),
                    probe(true),
                    "{version} {action} render={render}"
                );
            }
        }
    }
}
