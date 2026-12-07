use super::c3::{Fixture, integer, string};
use super::{Temp, fs, success};
use yuris_host::{Pixel, save_png, surface};

fn fixture(game: &Temp, output: Option<&Temp>) -> Fixture {
    let mut vm = Fixture::default();
    vm.game_root = Some(game.0.clone());
    vm.export_root = output.map(|folder| folder.0.clone());
    vm.binary = std::env::var_os("YURIS_SAVE_TEST_BINARY").map(Into::into);
    let mut pixels = surface(3, 2, [0; 4]).unwrap();
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        *pixel = Pixel([17 + x as u8 * 20, 53 + y as u8 * 30, 107, 37 + x as u8 * 80]);
    }
    save_png(&game.0.join("source.png"), &pixels).unwrap();
    vm.emit(
        "CG",
        &[
            ("ID", string("source")),
            ("NO", integer(2)),
            ("FILE", string("source.png")),
            ("X", integer(900)),
            ("Y", integer(-700)),
            ("E", integer(0)),
            ("A", integer(0)),
        ],
    );
    vm
}

#[test]
fn image_export_writes_each_builds_formats_through_the_cli() {
    const FORMATS: [(&str, &str, &[u8]); 4] = [
        ("BMP", "bmp", b"BM"),
        ("PNG", "png", b"\x89PNG"),
        ("JPG", "jpg", b"\xff\xd8"),
        ("WEBP", "webp", b"RIFF"),
    ];
    let mut jpegs = Vec::new();
    for version in [290, 481, 500, 555] {
        let game = Temp::new();
        let output = Temp::new();
        let mut vm = fixture(&game, Some(&output));
        if version == 290 {
            // Rendering needs 290's own window size.
            vm.packed.push(("yscfg.ybn", super::config_290()));
        }
        // The 290 and 500 operand tables have no WEBP.
        let formats = if matches!(version, 290 | 500) {
            &FORMATS[..3]
        } else {
            &FORMATS[..]
        };
        for (field, ..) in formats {
            let mut fields = vec![
                ("ID", string("source")),
                ("FILE", string("Wallpapers/Picture")),
                (*field, integer(1)),
            ];
            if version == 500 {
                fields[0].1 = string("source.2");
            } else {
                fields.push((if version == 290 { "NO" } else { "IDNO" }, integer(2)));
            }
            vm.emit("FILEACT", &fields);
        }
        let (result, _) = vm.execute_version(version, true);
        assert!(success(result).is_empty());
        let source = yuris_host::decode(&fs::read(game.0.join("source.png")).unwrap()).unwrap();
        for &(_, extension, signature) in formats {
            let path = output.0.join(format!("wallpapers/picture.{extension}"));
            assert!(
                path.is_file(),
                "FILEACT did not export {extension} in {version}"
            );
            let bytes = fs::read(path).unwrap();
            assert!(bytes.starts_with(signature));
            let decoded = yuris_host::decode(&bytes).unwrap();
            assert_eq!(decoded.dimensions(), (3, 2));
            if extension == "png" || extension == "webp" {
                assert_eq!(decoded.as_raw(), source.as_raw());
            } else if extension == "bmp" {
                for (got, source) in decoded.pixels().zip(source.pixels()) {
                    assert_eq!(&got.0[..3], &source.0[..3]);
                }
            }
            if extension == "webp" {
                assert!(bytes.windows(4).any(|bytes| bytes == b"VP8L"));
            }
            if extension == "jpg" {
                jpegs.push(bytes);
            }
        }
        assert!(!game.0.join("wallpapers").exists());
    }
    // 290's writer takes no SET and always uses quality 90, the others'
    // default. It reads its bottom-up rows from the top, so every build
    // writes the same upright file.
    assert_eq!(jpegs.len(), 4);
    assert!(jpegs.windows(2).all(|pair| pair[0] == pair[1]));
}

#[test]
fn image_export_and_later_save_steps_use_the_same_physical_file() {
    let game = Temp::new();
    let output = Temp::new();
    fs::create_dir(game.0.join("save")).unwrap();
    fs::write(game.0.join("save/victim.png"), b"previous saved file").unwrap();
    let mut vm = fixture(&game, Some(&output));
    vm.emit(
        "FILEACT",
        &[
            ("ID", string("source.2")),
            ("FILE", string("save/victim")),
            ("FILE2", string("save/kept.png")),
            ("COPY", integer(1)),
            ("DELETE", integer(1)),
        ],
    );
    success(vm.execute_version(555, true).0);
    let copied = fs::read(game.0.join("save/kept.png")).unwrap();
    assert!(
        copied.starts_with(b"\x89PNG"),
        "COPY must read the image just exported, not the old save file"
    );
    assert!(!game.0.join("save/victim.png").exists());
    assert_eq!(fs::read_dir(&output.0).unwrap().count(), 0);
}

#[test]
fn image_export_requires_an_explicit_root_in_automated_rendering() {
    let game = Temp::new();
    let mut vm = fixture(&game, None);
    vm.emit(
        "FILEACT",
        &[
            ("ID", string("source.2")),
            ("FILE", string("wallpapers/unchanged")),
        ],
    );
    let (result, _) = vm.execute_version(555, true);
    assert!(String::from_utf8_lossy(&result.stderr).contains("stubbed FILEACT: 1"));
    success(result);
    assert!(!game.0.join("wallpapers").exists());
}

#[test]
fn image_export_uses_the_logical_size_after_remalloc_shrinks_a_bitmap() {
    let game = Temp::new();
    let output = Temp::new();
    let mut vm = fixture(&game, Some(&output));
    vm.emit(
        "CG",
        &[
            ("ID", string("small")),
            ("FILE", string("source.png")),
            ("REMALLOC", integer(1)),
        ],
    );
    vm.emit(
        "CGACT",
        &[
            ("ID", string("source.2")),
            ("ID2", string("small")),
            ("SIZE", integer(1)),
            ("SX", integer(2)),
            ("SY", integer(1)),
        ],
    );
    for field in ["BMP", "PNG", "JPG", "WEBP"] {
        vm.emit(
            "FILEACT",
            &[
                ("ID", string("small")),
                ("FILE", string("small")),
                (field, integer(1)),
            ],
        );
    }
    success(vm.execute_version(555, true).0);
    for extension in ["bmp", "png", "jpg", "webp"] {
        let decoded =
            yuris_host::decode(&fs::read(output.0.join(format!("small.{extension}"))).unwrap())
                .unwrap();
        assert_eq!(decoded.dimensions(), (2, 1));
    }
}
