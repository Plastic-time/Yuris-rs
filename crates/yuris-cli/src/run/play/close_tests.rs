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
            testing::post_close(window);
            assert!(!messages(), "mode {value} must post WM_QUIT");
            assert!(!testing::window_exists(window), "mode {value}");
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
