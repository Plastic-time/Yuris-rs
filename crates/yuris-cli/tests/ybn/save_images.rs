use super::{Temp, fixture, fs, integer, scalar, string, success, word};
use yuris_host::{Pixel, save_png, surface};

fn round_trip(version: u32, memory: bool) {
    let folder = Temp::new();
    let colors = [
        [128, 128, 128, 0],
        [0x83, 0xa5, 0xc7, 37],
        [0x29, 0x4b, 0x6d, 128],
        [0x95, 0xb7, 0xd9, 255],
        [0x31, 0x53, 0x75, 91],
        [0xa1, 0xc3, 0xe5, 207],
    ];
    let mut image = surface(2, 3, [0; 4]).unwrap();
    for (index, color) in colors.iter().enumerate() {
        image.put_pixel(index as u32 % 2, index as u32 / 2, Pixel(*color));
    }
    save_png(&folder.0.join("original.png"), &image).unwrap();
    save_png(
        &folder.0.join("changed.png"),
        &surface(4, 1, [0xec, 0x8d, 0x26, 88]).unwrap(),
    )
    .unwrap();
    let mut vm = fixture(&folder);
    vm.emit(
        "CG",
        &[
            ("ID", string("source")),
            ("FILE", string("original.png")),
            ("Z", integer(17)),
            ("X", integer(11)),
            ("Y", integer(-7)),
            ("E", integer(0)),
            ("A", integer(91)),
        ],
    );
    vm.emit(
        "SAVE",
        &[
            ("DNO", integer(1)),
            ("ID", string("source")),
            ("SET", scalar()),
        ],
    );
    // Staging owns the bitmap snapshot before the later FILE/MEM write.
    vm.emit(
        "CG",
        &[("ID", string("source")), ("FILE", string("changed.png"))],
    );
    let transport = if memory {
        ("MEM", integer(37))
    } else {
        ("FILE", string("image.sd"))
    };
    // No DNO bypasses selection/capture even with both ID and a group flag.
    vm.emit(
        "SAVE",
        &[
            transport.clone(),
            ("ID", string("source")),
            ("G_INT", integer(0)),
        ],
    );
    vm.emit(
        "CG",
        &[
            ("ID", string("target")),
            ("FILE", string("changed.png")),
            ("Z", integer(31)),
            ("X", integer(-9)),
            ("Y", integer(12)),
            ("E", integer(0)),
            ("A", integer(117)),
        ],
    );
    vm.emit(
        "LOAD",
        &[transport, ("DNO", integer(1)), ("ID", string("target"))],
    );
    for (index, field) in ["SX", "SY", "X", "Y", "E", "A", "Z"]
        .into_iter()
        .enumerate()
    {
        vm.emit(
            "CGINFO",
            &[
                ("ID", string("target")),
                (field, integer(0)),
                ("LET", scalar()),
            ],
        );
        vm.emit(
            "SAVE",
            &[("DNO", integer(10 + index as i64)), ("SET", scalar())],
        );
    }
    vm.emit("SAVE", &[("FILE", string("properties.sd"))]);
    let (output, pixels) = vm.execute_version(version, true);
    assert!(success(output).is_empty());
    // Capture does not print expressions. Read its saved query results in a
    // separate terminal fixture through the already supported value route.
    let reader_folder = Temp::new();
    fs::create_dir(reader_folder.0.join("save")).unwrap();
    fs::copy(
        folder.0.join("save/properties.sd"),
        reader_folder.0.join("save/properties.sd"),
    )
    .unwrap();
    let mut reader = fixture(&reader_folder);
    for index in 0..7 {
        reader.emit(
            "LOAD",
            &[
                ("FILE", string("properties.sd")),
                ("DNO", integer(10 + index)),
                ("LET", scalar()),
            ],
        );
        reader.emit("_", &[("", scalar())]);
    }
    assert_eq!(
        success(reader.execute_version(version, false).0),
        "2\n3\n0\n0\n1\n256\n1\n",
        "{version} memory={memory}"
    );
    let pixels = pixels.unwrap();
    for (index, color) in colors.iter().enumerate() {
        // LOAD recreates an opaque image while retaining the stored alpha
        // bytes. Drawing must not infer a new alpha flag from those bytes.
        assert_eq!(
            pixels.get_pixel(index as u32 % 2, index as u32 / 2).0,
            [color[0], color[1], color[2], 255],
            "{version} memory={memory} pixel={index}"
        );
    }
    if !memory {
        let file = fs::read(folder.0.join("save/image.sd")).unwrap();
        assert_eq!(&file[0x1014..0x1018], &[1, 1, 0, 0]);
        assert_eq!(word(&file, 0x1018) as usize, file.len() - 0x1020);
        let header = if version == 481 { 0x640 } else { 0x690 };
        assert_eq!(word(&file, 0x101c), 8 + header + 24);
    }
}

#[test]
fn version_481_file_images_keep_staged_pixels_and_restore_defaults() {
    round_trip(481, false);
}

#[test]
fn version_555_file_images_keep_staged_pixels_and_restore_defaults() {
    round_trip(555, false);
}

#[test]
fn version_481_memory_images_keep_staged_pixels_and_restore_defaults() {
    round_trip(481, true);
}

#[test]
fn version_555_memory_images_keep_staged_pixels_and_restore_defaults() {
    round_trip(555, true);
}

#[test]
fn image_idno_zero_selects_the_suffixed_source_and_destination() {
    for version in [481, 555] {
        let folder = Temp::new();
        let red = [177, 23, 41, 255];
        let green = [31, 193, 79, 255];
        for (name, color) in [("red.png", red), ("green.png", green)] {
            save_png(&folder.0.join(name), &surface(1, 1, color).unwrap()).unwrap();
        }
        let mut vm = fixture(&folder);
        for command in ["CG", "SAVE", "LOAD"] {
            vm.argument_flags.push((command, "IDNO", 1));
        }
        vm.emit(
            "CG",
            &[
                ("ID", string("src")),
                ("FILE", string("red.png")),
                ("E", integer(0)),
            ],
        );
        vm.emit(
            "CG",
            &[
                ("ID", string("src")),
                ("IDNO", integer(0)),
                ("FILE", string("green.png")),
                ("E", integer(0)),
            ],
        );
        vm.emit(
            "SAVE",
            &[
                ("DNO", integer(1)),
                ("ID", string("src")),
                ("IDNO", integer(0)),
            ],
        );
        vm.emit("SAVE", &[("FILE", string("zero.sd"))]);
        vm.emit(
            "CG",
            &[
                ("ID", string("dst")),
                ("FILE", string("red.png")),
                ("X", integer(1)),
                ("Z", integer(2)),
            ],
        );
        vm.emit(
            "CG",
            &[
                ("ID", string("dst")),
                ("IDNO", integer(0)),
                ("FILE", string("red.png")),
                ("E", integer(0)),
            ],
        );
        vm.emit(
            "LOAD",
            &[
                ("FILE", string("zero.sd")),
                ("DNO", integer(1)),
                ("ID", string("dst")),
                ("IDNO", integer(0)),
            ],
        );
        let (output, pixels) = vm.execute_version(version, true);
        success(output);
        let pixels = pixels.unwrap();
        assert_eq!(pixels.get_pixel(0, 0).0, green, "{version}");
        assert_eq!(pixels.get_pixel(1, 0).0, red, "{version}");
    }
}

#[test]
fn a_missing_image_load_target_is_reported_before_reading_the_file() {
    for version in [481, 555] {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        vm.emit(
            "LOAD",
            &[
                ("ID", string("missing")),
                ("FILE", string("absent.sd")),
                ("DNO", integer(1)),
            ],
        );
        let (output, _) = vm.execute_version(version, true);
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains("missing image save/load layer"),
            "{version}: {error}"
        );
        assert!(!folder.0.join("save").exists());
    }
}

#[test]
fn image_operands_are_evaluated_before_the_handler_looks_up_the_target() {
    for version in [481, 555] {
        for command in ["SAVE", "LOAD"] {
            for field in ["FILE", "DNO", "MEM"] {
                let folder = Temp::new();
                let mut vm = fixture(&folder);
                let mut missing = b"H\x03\0@".to_vec();
                missing.extend(65000u16.to_le_bytes());
                vm.emit(command, &[("ID", string("missing")), (field, missing)]);
                let (output, _) = vm.execute_version(version, true);
                assert!(!output.status.success());
                let error = String::from_utf8_lossy(&output.stderr);
                assert!(
                    error.contains("unresolved variable 65000"),
                    "{version} {command} {field}: {error}"
                );
                assert!(!folder.0.join("save").exists());
            }
        }
    }
}
