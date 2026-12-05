use super::{Temp, fixture, fs, integer, scalar, string, success, word};
use yuris_host::{Pixel, save_png, surface};

fn round_trip(version: u32, memory: bool) {
    let folder = Temp::new();
    let colors = [
        [0x17, 0x39, 0x5b, 0],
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
    vm.emit("SAVE", std::slice::from_ref(&transport));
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
    for field in ["SX", "SY", "X", "Y", "E", "A", "Z"] {
        vm.emit(
            "CGINFO",
            &[
                ("ID", string("target")),
                (field, integer(0)),
                ("LET", scalar()),
            ],
        );
        vm.emit("_", &[("", scalar())]);
    }
    let (output, pixels) = vm.execute_version(version, true);
    assert_eq!(
        success(output),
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
