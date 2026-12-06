use super::*;
use yuris_core::vm::VisualOperand;
use yuris_core::ybn::Config;
use yuris_desktop::testing;

fn open(version: u32, caption: &[u8]) -> io::Result<Play> {
    let mut bytes = b"YSCF".to_vec();
    bytes.extend(555u32.to_le_bytes());
    bytes.resize(16, 0);
    bytes.extend(128u32.to_le_bytes());
    bytes.extend(48u32.to_le_bytes());
    bytes.resize(76, 0);
    bytes.extend(u16::try_from(caption.len()).unwrap().to_le_bytes());
    bytes.extend(caption);
    let config = Config::read(&bytes).unwrap();
    let mut play = Play::new(
        Options {
            muted: true,
            ..Options::default()
        },
        (i64::from(config.width), i64::from(config.height)),
        config.caption,
        false,
        version,
    )?;
    play.script_version(version);
    Ok(play)
}

fn rename(play: &mut Play, index: usize, caption: &[u8]) {
    let command = VisualCommand {
        name: b"WINDOW",
        operands: vec![
            VisualOperand::new(b"NO", VisualResult::Integer(index as i64)),
            VisualOperand::new(b"CAPTION", VisualResult::Text(caption.to_vec())),
            VisualOperand::new(b"CLOSEMODE", VisualResult::Integer(1)),
        ],
    };
    play.visual(
        Site {
            script: 0,
            offset: 0,
            line: 0,
            opcode: 0,
        },
        &command,
        &mut Assets::new(&std::env::temp_dir()).unwrap(),
    )
    .unwrap();
}

fn confirm(play: &mut Play, index: usize) -> testing::DialogCall {
    testing::answer_next_dialog(7);
    testing::post_system_command(&play.views[index].as_ref().unwrap().native, 0xf060);
    assert!(play.next_frame().unwrap().is_some());
    testing::take_dialog_call().unwrap()
}

#[test]
fn modern_confirmation_keeps_the_application_caption_after_window_renames() {
    testing::on_hidden_desktop(|| {
        let mut play = open(555, b"Configured application").unwrap();
        assert_eq!(
            testing::window_caption(&play.views[0].as_ref().unwrap().native),
            "Configured application"
        );
        rename(&mut play, 0, b"Live main caption");
        rename(&mut play, 1, b"Live secondary caption");
        for (index, caption) in [(0, "Live main caption"), (1, "Live secondary caption")] {
            assert_eq!(
                testing::window_caption(&play.views[index].as_ref().unwrap().native),
                caption
            );
            assert_eq!(confirm(&mut play, index).caption, "Configured application");
        }
    });
}

#[test]
fn modern_empty_application_caption_becomes_one_space() {
    testing::on_hidden_desktop(|| {
        for caption in [b"".as_slice(), b"\0ignored"] {
            let mut play = open(555, caption).unwrap();
            assert_eq!(
                testing::window_caption(&play.views[0].as_ref().unwrap().native),
                " "
            );
            rename(&mut play, 0, b"Renamed");
            assert_eq!(confirm(&mut play, 0).caption, " ");
        }
    });
}

#[test]
fn modern_application_caption_uses_the_c_string_before_decoding_or_limiting() {
    testing::on_hidden_desktop(|| {
        for caption in [
            b"Config\0\x81".to_vec(),
            [vec![b'X'; 128], b"\0tail".to_vec()].concat(),
        ] {
            let expected =
                String::from_utf8(caption.split(|&byte| byte == 0).next().unwrap().to_vec())
                    .unwrap();
            let mut play = open(555, &caption).unwrap();
            assert_eq!(
                testing::window_caption(&play.views[0].as_ref().unwrap().native),
                expected
            );
            rename(&mut play, 0, b"Renamed");
            assert_eq!(confirm(&mut play, 0).caption, expected);
        }
    });
}

#[test]
fn modern_application_caption_limit_counts_cp932_bytes() {
    testing::on_hidden_desktop(|| {
        for caption in [vec![b'X'; 128], b"\x82\xa0".repeat(64)] {
            let expected = decode_text(&caption).unwrap();
            let play = open(555, &caption).unwrap();
            assert_eq!(
                testing::window_caption(&play.views[0].as_ref().unwrap().native),
                expected
            );
        }
        for caption in [vec![b'X'; 129], b"\x82\xa0".repeat(65)] {
            let result = open(555, &caption);
            assert!(
                result.is_err(),
                "A non-NUL caption exceeding 128 bytes must fail"
            );
            assert_eq!(result.err().unwrap().kind(), io::ErrorKind::InvalidData);
        }
    });
}

#[test]
fn older_application_captions_keep_the_existing_fallback_and_confirmation() {
    testing::on_hidden_desktop(|| {
        for version in [481, 500] {
            for caption in [vec![], vec![b'X'; 129]] {
                let mut play = open(version, &caption).unwrap();
                let expected = if caption.is_empty() {
                    "YU-RIS".to_owned()
                } else {
                    String::from_utf8(caption).unwrap()
                };
                assert_eq!(
                    testing::window_caption(&play.views[0].as_ref().unwrap().native),
                    expected
                );
                rename(&mut play, 0, b"Renamed");
                assert_eq!(confirm(&mut play, 0).caption, "終了確認");
            }
        }
    });
}

#[test]
fn runtime_c_string_window_captions_match_the_native_title_and_query() {
    testing::on_hidden_desktop(|| {
        for version in [247, 290, 481, 500, 555] {
            let mut play = open(version, b"Application").unwrap();
            for index in 0..2 {
                for (bytes, prefix) in [
                    (b"Live\0ignored".as_slice(), b"Live".as_slice()),
                    (b"\x82\xa0\0\x81", b"\x82\xa0"),
                    (b"\0\x81", b""),
                ] {
                    rename(&mut play, index, bytes);
                    let query = VisualCommand {
                        name: b"WINDOWINFO",
                        operands: vec![
                            VisualOperand::new(b"NO", VisualResult::Integer(index as i64)),
                            VisualOperand::new(b"CAPTION", VisualResult::Integer(1)),
                        ],
                    };
                    let VisualResult::Text(actual) = play.window_info(&query).unwrap() else {
                        panic!("caption query did not return text");
                    };
                    assert_eq!(actual, prefix, "version {version}, window {index}");
                    assert_eq!(
                        testing::window_caption(&play.views[index].as_ref().unwrap().native),
                        decode_text(prefix).unwrap()
                    );
                }
            }
        }
    });
}

#[test]
fn runtime_c_string_dialogs_decode_only_the_prefix_and_keep_invalid_prefix_errors() {
    testing::on_hidden_desktop(|| {
        for version in [247, 290, 481, 500, 555] {
            let mut play = open(version, b"Application").unwrap();
            for (bytes, prefix) in [
                (b"Live\0ignored".as_slice(), b"Live".as_slice()),
                (b"\x82\xa0\0\x81", b"\x82\xa0"),
                (b"\0\x81", b""),
            ] {
                testing::answer_next_dialog(1);
                let command = VisualCommand {
                    name: b"DIALOG",
                    operands: vec![
                        VisualOperand::new(b"STR", VisualResult::Text(bytes.to_vec())),
                        VisualOperand::new(b"CAPTION", VisualResult::Text(bytes.to_vec())),
                    ],
                };
                assert!(matches!(
                    play.dialog(&command).unwrap(),
                    VisualResult::Integer(1)
                ));
                let call = testing::take_dialog_call().unwrap();
                assert_eq!(call.text, decode_text(prefix).unwrap());
                assert_eq!(call.caption, decode_text(prefix).unwrap());
            }
            for field in [b"STR".as_slice(), b"CAPTION"] {
                let command = VisualCommand {
                    name: b"DIALOG",
                    operands: vec![VisualOperand::new(
                        field,
                        VisualResult::Text(b"\x81\0ignored".to_vec()),
                    )],
                };
                assert!(play.dialog(&command).is_err());
            }
        }
    });
}
