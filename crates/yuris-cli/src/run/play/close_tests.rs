use super::*;
use yuris_core::vm::VisualOperand;
use yuris_desktop::testing;

fn play(version: u32) -> Play {
    let mut play = Play::new(
        Options {
            muted: true,
            ..Options::default()
        },
        (64, 48),
        b"Close message test",
        false,
        version,
    )
    .unwrap();
    play.script_version(version);
    play
}

fn mode(play: &mut Play, window: usize, mode: i64) {
    let mut operands = vec![
        VisualOperand::new(b"NO", VisualResult::Integer(window as i64)),
        VisualOperand::new(b"CLOSEMODE", VisualResult::Integer(mode)),
    ];
    if window != 0 {
        operands.push(VisualOperand::new(
            b"CAPTION",
            VisualResult::Text(b"Secondary close test".to_vec()),
        ));
    }
    let command = VisualCommand {
        name: b"WINDOW",
        operands,
    };
    let mut assets = Assets::new(&std::env::temp_dir()).unwrap();
    play.visual(
        Site {
            script: 0,
            offset: 0,
            line: 0,
            opcode: 0,
        },
        &command,
        &mut assets,
    )
    .unwrap();
}

#[test]
fn direct_close_destroys_the_main_hwnd_in_every_close_mode() {
    testing::on_hidden_desktop(|| {
        for value in 0..=2 {
            let mut play = play(555);
            mode(&mut play, 0, value);
            let window = &play.views[0].as_ref().unwrap().native;
            assert!(testing::window_exists(window));
            assert!(play.main_window().is_some(), "mode {value}");
            testing::post_close(window);
            assert!(!messages(), "mode {value} must post WM_QUIT");
            assert!(!testing::window_exists(window), "mode {value}");
            // The run has not ended yet, but a FILEACT dialog must not take
            // the dead window as its owner.
            assert!(play.main_window().is_none(), "mode {value}");
        }
    });
}

#[test]
fn direct_secondary_close_quits_unless_its_mode_is_three() {
    testing::on_hidden_desktop(|| {
        for value in 0..=3 {
            let mut play = play(555);
            mode(&mut play, 1, value);
            let window = &play.views[1].as_ref().unwrap().native;
            testing::post_close(window);
            assert_eq!(messages(), value == 3, "mode {value}");
            assert!(!testing::window_exists(window), "mode {value}");
            assert!(testing::window_exists(
                &play.views[0].as_ref().unwrap().native
            ));
            if value == 3 {
                assert!(play.next_frame().unwrap().is_some());
                assert!(play.views[1].is_none());
            }
        }
    });
}

#[test]
fn mode_zero_system_close_only_publishes_one_script_request() {
    testing::on_hidden_desktop(|| {
        let mut play = play(555);
        mode(&mut play, 0, 0);
        testing::post_system_command(&play.views[0].as_ref().unwrap().native, 0x1234_f06f);
        let frame = play.next_frame().unwrap().unwrap();
        assert!(frame.close_requested);
        assert!(testing::window_exists(
            &play.views[0].as_ref().unwrap().native
        ));
        assert!(!play.next_frame().unwrap().unwrap().close_requested);
    });
}

#[test]
fn mode_two_system_close_destroys_the_hwnd_during_dispatch() {
    testing::on_hidden_desktop(|| {
        for number in [0, 1] {
            let mut play = play(555);
            mode(&mut play, number, 2);
            let window = &play.views[number].as_ref().unwrap().native;
            testing::post_system_command(window, 0xf060);
            assert!(!messages(), "window {number} must post WM_QUIT");
            assert!(!testing::window_exists(window), "window {number}");
        }
    });
}

#[test]
fn mode_two_system_close_with_high_bits_exits_even_if_windows_keeps_the_hwnd() {
    testing::on_hidden_desktop(|| {
        for number in [0, 1] {
            for command in [0x1234_f06f, 0xf123_f060] {
                let mut play = play(555);
                mode(&mut play, number, 2);
                let window = &play.views[number].as_ref().unwrap().native;
                testing::post_system_command(window, command);
                assert!(!play.movie_wait().unwrap(), "window {number}, {command:x}");
                assert!(testing::window_exists(
                    &play.views[number].as_ref().unwrap().native
                ));
                assert!(play.next_frame().unwrap().is_none());
            }
        }
    });
}

#[test]
fn a_dispatched_mode_zero_request_survives_a_later_mode_change() {
    testing::on_hidden_desktop(|| {
        let mut play = play(555);
        mode(&mut play, 0, 0);
        testing::post_system_command(&play.views[0].as_ref().unwrap().native, 0xf060);
        assert!(messages());
        mode(&mut play, 0, 2);
        assert!(play.next_frame().unwrap().unwrap().close_requested);
    });
}

#[test]
fn a_close_request_survives_retiring_its_secondary_window() {
    testing::on_hidden_desktop(|| {
        let mut play = play(555);
        mode(&mut play, 1, 0);
        testing::post_system_command(&play.views[1].as_ref().unwrap().native, 0xf060);
        assert!(messages());
        mode(&mut play, 1, 3);
        testing::post_close(&play.views[1].as_ref().unwrap().native);
        assert!(messages());
        let frame = play.next_frame().unwrap().unwrap();
        assert!(frame.close_requested);
        assert!(play.views[1].is_none());
        assert!(!play.next_frame().unwrap().unwrap().close_requested);
    });
}

#[test]
fn a_dispatched_mode_two_exit_survives_a_later_mode_change() {
    testing::on_hidden_desktop(|| {
        let mut play = play(555);
        mode(&mut play, 1, 2);
        testing::post_system_command(&play.views[1].as_ref().unwrap().native, 0x1234_f060);
        assert!(messages());
        mode(&mut play, 1, 3);
        assert!(!play.movie_wait().unwrap());
        assert!(play.next_frame().unwrap().is_none());
    });
}

#[test]
fn mode_three_system_close_retires_only_the_secondary_window() {
    testing::on_hidden_desktop(|| {
        let mut play = play(555);
        mode(&mut play, 1, 3);
        let window = &play.views[1].as_ref().unwrap().native;
        testing::post_system_command(window, 0xf06f);
        assert!(messages());
        assert!(!testing::window_exists(window));
        let frame = play.next_frame().unwrap().unwrap();
        assert!(!frame.close_requested);
        assert!(play.views[1].is_none());
        assert!(testing::window_exists(
            &play.views[0].as_ref().unwrap().native
        ));
    });
}

#[test]
fn direct_main_close_ends_a_movie_wait_in_every_mode() {
    testing::on_hidden_desktop(|| {
        for value in 0..=2 {
            let mut play = play(555);
            mode(&mut play, 0, value);
            testing::post_close(&play.views[0].as_ref().unwrap().native);
            assert!(!play.movie_wait().unwrap(), "mode {value}");
            assert!(play.movie_cancelled());
            assert!(play.next_frame().unwrap().is_none());
        }
    });
}

#[test]
fn direct_secondary_close_ends_a_movie_wait_except_in_mode_three() {
    testing::on_hidden_desktop(|| {
        for value in 0..=3 {
            let mut play = play(555);
            mode(&mut play, 1, value);
            testing::post_close(&play.views[1].as_ref().unwrap().native);
            assert_eq!(play.movie_wait().unwrap(), value == 3, "mode {value}");
            assert_eq!(play.movie_cancelled(), value != 3, "mode {value}");
            assert_eq!(play.next_frame().unwrap().is_some(), value == 3);
            assert!(play.views[1].is_none());
        }
    });
}

#[test]
fn dropping_open_game_windows_does_not_leave_a_quit_message() {
    testing::on_hidden_desktop(|| {
        for value in 0..=2 {
            let mut play = play(555);
            mode(&mut play, 0, value);
            mode(&mut play, 1, value);
            drop(play);
            assert!(messages(), "mode {value}");
        }
    });
}

#[test]
fn older_script_close_messages_keep_their_existing_request_path() {
    testing::on_hidden_desktop(|| {
        for version in [481, 500] {
            for system in [false, true] {
                let mut play = play(version);
                mode(&mut play, 0, 0);
                let window = &play.views[0].as_ref().unwrap().native;
                if system {
                    testing::post_system_command(window, 0xf060);
                } else {
                    testing::post_close(window);
                }
                assert!(messages());
                assert!(testing::window_exists(window));
                assert!(play.next_frame().unwrap().unwrap().close_requested);
            }
        }
    });
}

#[test]
fn closing_a_secondary_during_a_declined_confirmation_retires_its_view() {
    testing::on_hidden_desktop(|| {
        let mut play = play(555);
        mode(&mut play, 0, 1);
        mode(&mut play, 1, 3);
        testing::close_during_next_dialog(&play.views[1].as_ref().unwrap().native, 7);
        testing::post_system_command(&play.views[0].as_ref().unwrap().native, 0xf060);
        let frame = play.next_frame().unwrap().unwrap();
        assert!(!frame.close_requested);
        assert!(play.views[1].is_none());
        assert!(testing::window_exists(
            &play.views[0].as_ref().unwrap().native
        ));
        assert!(play.next_frame().unwrap().is_some());
    });
}

#[test]
fn closing_the_main_window_during_a_declined_confirmation_ends_cleanly() {
    testing::on_hidden_desktop(|| {
        let mut game = play(555);
        mode(&mut game, 0, 1);
        let main = &game.views[0].as_ref().unwrap().native;
        testing::close_during_next_dialog(main, 7);
        testing::post_system_command(main, 0xf060);
        assert!(game.next_frame().unwrap().is_none());
        drop(game);
        assert!(messages(), "The modal close must consume its quit message");
        assert!(play(555).next_frame().unwrap().is_some());
    });
}

#[test]
fn closing_the_main_window_during_a_popup_ends_without_posting_to_a_dead_hwnd() {
    testing::on_hidden_desktop(|| {
        for value in 0..=2 {
            let mut play = play(555);
            mode(&mut play, 0, value);
            let main = &play.views[0].as_ref().unwrap().native;
            testing::close_during_next_popup(main, (10, 10), 0);
            play.menu_popup(yuris_core::vm::MenuSnapshot {
                items: vec![yuris_core::vm::MenuItem {
                    name: b"Close test".to_vec(),
                    enabled: true,
                    checked: false,
                    code: 42,
                    children: None,
                }],
                complete: true,
            })
            .unwrap();
            assert!(play.next_frame().unwrap().is_none(), "mode {value}");
            assert!(messages(), "mode {value} left a quit message");
        }
    });
}

fn script_dialog_close(input: bool) {
    use std::collections::HashMap;
    use yuris_core::vm::{Program, Stop};
    use yuris_core::ybn::{Command, CommandArgument, Commands, Label, Labels, Script, Variables};

    for query in [true, false] {
        let mut host = super::menu_events_tests::host();
        let Some(crate::run::Display::Desktop(play)) = &host.display else {
            unreachable!()
        };
        testing::close_during_next_dialog(
            &play.views[0].as_ref().unwrap().native,
            if input { 0 } else { 7 },
        );
        let definition = |name, fields: &[&'static [u8]]| Command {
            name,
            arguments: fields
                .iter()
                .map(|&name| CommandArgument {
                    name,
                    type_code: 0,
                    flags: 0,
                })
                .collect(),
        };
        let tail = [0; 37 + 256];
        let commands = Commands {
            reserved: 0,
            commands: vec![
                definition(b"DIALOG", &[b"INPUT", b"YESNO"]),
                definition(b"WINDOWINFO", &[b"WSX"]),
                definition(b"END", &[]),
            ],
            trailing: &tail,
        };
        let mut steps = vec![(0u8, if input { 0u16 } else { 1u16 })];
        if query {
            steps.push((1, 0));
        }
        let count = steps.len() + 1;
        let (mut code, mut args, mut data) = (Vec::new(), Vec::new(), Vec::new());
        for (opcode, field) in steps {
            code.extend([opcode, 1, 0, 0]);
            let payload = [vec![b'L', 8, 0], 0i64.to_le_bytes().to_vec()].concat();
            args.extend(field.to_le_bytes());
            args.extend([1, 0]);
            args.extend((payload.len() as u32).to_le_bytes());
            args.extend((data.len() as u32).to_le_bytes());
            data.extend(payload);
        }
        code.extend([2, 0, 0, 0]);
        let mut bytes = b"YSTB".to_vec();
        bytes.extend(555u32.to_le_bytes());
        for value in [
            count as u32,
            code.len() as u32,
            args.len() as u32,
            data.len() as u32,
            count as u32 * 4,
            0,
        ] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(code);
        bytes.extend(args);
        bytes.extend(data);
        bytes.resize(bytes.len() + count * 4, 0);
        let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![Label {
                name: b"SYSTEM_START",
                checksum: 0,
                instruction: 0,
                script_id: 1,
                if_depth: 0,
                loop_depth: 0,
            }],
        };
        let variables = Variables { variables: vec![] };
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        };
        let result = program.run(&mut host, Limits::default());
        assert!(
            matches!(result, Ok(Stop::Closed)),
            "input={input}, query={query}: {result:?}"
        );
        drop(host);
        assert!(
            messages(),
            "input={input}, query={query} left a quit message"
        );
    }
}

#[test]
fn closing_during_a_script_message_dialog_stops_before_the_next_command() {
    testing::on_hidden_desktop(|| script_dialog_close(false));
}

#[test]
fn closing_during_a_script_input_dialog_stops_before_the_next_command() {
    testing::on_hidden_desktop(|| script_dialog_close(true));
}

#[test]
fn modern_close_confirmation_uses_native_information_flags() {
    testing::on_hidden_desktop(|| {
        for index in [0, 1] {
            let mut play = play(555);
            mode(&mut play, index, 1);
            testing::answer_next_dialog(7);
            testing::post_system_command(&play.views[index].as_ref().unwrap().native, 0xf060);
            assert!(play.next_frame().unwrap().is_some());
            let call = testing::take_dialog_call().unwrap();
            assert_eq!(call.flags, 0x44, "window {index}");
        }
    });
}

#[test]
fn modern_close_confirmation_uses_native_default_text() {
    testing::on_hidden_desktop(|| {
        for index in [0, 1] {
            let mut play = play(555);
            mode(&mut play, index, 1);
            testing::answer_next_dialog(7);
            testing::post_system_command(&play.views[index].as_ref().unwrap().native, 0xf060);
            assert!(play.next_frame().unwrap().is_some());
            let call = testing::take_dialog_call().unwrap();
            assert_eq!(call.text, "終了します。よろしいですか？", "window {index}");
        }
    });
}

#[test]
fn modern_close_confirmation_only_no_cancels() {
    testing::on_hidden_desktop(|| {
        for index in [0, 1] {
            for answer in [0, 6, 7] {
                let mut play = play(555);
                mode(&mut play, index, 1);
                testing::answer_next_dialog(answer);
                testing::post_system_command(&play.views[index].as_ref().unwrap().native, 0xf060);
                assert_eq!(
                    play.next_frame().unwrap().is_some(),
                    answer == 7,
                    "window {index}, answer {answer}"
                );
                let alive = play.views[index]
                    .as_ref()
                    .is_some_and(|view| testing::window_exists(&view.native));
                assert_eq!(alive, answer == 7, "window {index}, answer {answer}");
                drop(play);
                assert!(messages(), "window {index}, answer {answer}");
            }
        }
    });
}

#[test]
fn older_close_confirmation_keeps_its_existing_parameters_and_policy() {
    testing::on_hidden_desktop(|| {
        for version in [481, 500] {
            for answer in [0, 6, 7] {
                let mut play = play(version);
                mode(&mut play, 0, 1);
                testing::answer_next_dialog(answer);
                testing::post_system_command(&play.views[0].as_ref().unwrap().native, 0xf060);
                assert_eq!(
                    play.next_frame().unwrap().is_some(),
                    answer != 6,
                    "version {version}, answer {answer}"
                );
                let call = testing::take_dialog_call().unwrap();
                assert_eq!(call.flags, 4);
                assert_eq!(call.text, "アプリケーションを終了しますか？");
                assert_eq!(call.caption, "終了確認");
            }
        }
    });
}

#[test]
fn modern_close_modes_validate_the_low_dword_before_the_byte_setter() {
    testing::on_hidden_desktop(|| {
        for index in [0, 1] {
            for (value, expected) in [
                (0x1_0000_0000, 0),
                (0x1_0000_0001, 1),
                (-0xffff_ffff, 1),
                (0x1_0000_0002, 2),
            ] {
                let mut play = play(555);
                mode(&mut play, index, value);
                assert_eq!(play.views[index].as_ref().unwrap().close_mode, expected);
            }
        }
        for (index, value) in [
            (0, 3),
            (0, 0x1_0000_0003),
            (0, 127),
            (0, 128),
            (0, -1),
            (0, 257),
            (1, 257),
            (1, 259),
            (1, -1),
            (1, 128),
        ] {
            let mut play = play(555);
            mode(&mut play, index as usize, 1);
            let command = VisualCommand {
                name: b"WINDOW",
                operands: vec![
                    VisualOperand::new(b"NO", VisualResult::Integer(index)),
                    VisualOperand::new(b"CLOSEMODE", VisualResult::Integer(value)),
                ],
            };
            let error = play
                .window(
                    Site {
                        script: 0,
                        offset: 0,
                        line: 0,
                        opcode: 0,
                    },
                    &command,
                )
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                "invalid WINDOW CLOSEMODE for this window",
                "window {index} mode {value} must fail after operand validation"
            );
        }
    });
}

#[test]
fn wrapped_confirmation_keeps_the_application_title_and_default_message() {
    testing::on_hidden_desktop(|| {
        for index in [0, 1] {
            let mut play = play(555);
            mode(&mut play, index, 0x1_0000_0001);
            testing::answer_next_dialog(7);
            testing::post_system_command(&play.views[index].as_ref().unwrap().native, 0xf060);
            assert!(play.next_frame().unwrap().is_some());
            let call = testing::take_dialog_call().unwrap();
            assert_eq!(call.caption, "Close message test");
            assert_eq!(call.text, "終了します。よろしいですか？");
            assert_eq!(call.flags, 0x44);
        }
    });
}

#[test]
fn confirmation_does_not_itself_compensate_the_running_game_clock() {
    testing::on_hidden_desktop(|| {
        for background in [false, true] {
            let mut play = play(555);
            mode(&mut play, 0, 1);
            testing::set_active(&play.views[0].as_ref().unwrap().native, true);
            play.run_in_background = background;
            play.start = Instant::now() - Duration::from_secs(5);
            let paused = play.paused;
            testing::answer_next_dialog(7);
            testing::post_system_command(&play.views[0].as_ref().unwrap().native, 0xf060);
            let time = play.poll().unwrap().unwrap();
            assert_eq!(play.paused, paused);
            assert_eq!(time.game_ms, time.elapsed_ms);
            assert_eq!(testing::take_dialog_call().unwrap().flags, 0x44);
        }
    });
}
