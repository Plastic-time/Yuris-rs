use super::*;
use yuris_core::vm::VisualOperand;
use yuris_desktop::testing;

fn command(play: &mut Play, name: &'static [u8], values: &[(&'static [u8], i64)]) {
    play.visual(
        Site {
            script: 0,
            offset: 0,
            line: 0,
            opcode: 0,
        },
        &VisualCommand {
            name,
            operands: values
                .iter()
                .map(|&(name, value)| VisualOperand::new(name, VisualResult::Integer(value)))
                .collect(),
        },
        &mut Assets::new(&std::env::temp_dir()).unwrap(),
    )
    .unwrap();
}

fn play(version: u32) -> Play {
    let mut play = Play::new(
        Options {
            muted: true,
            ..Options::default()
        },
        (64, 48),
        b"Close cursor test",
        false,
        version,
    )
    .unwrap();
    play.script_version(version);
    play.views[1] = Some(View::open(b"Secondary close cursor", (64, 48), Some(1)).unwrap());
    for index in 0..=1 {
        command(&mut play, b"WINDOW", &[(b"NO", index), (b"CLOSEMODE", 1)]);
        play.views[index as usize]
            .as_ref()
            .unwrap()
            .native
            .set_cursor_shape(index as usize)
            .unwrap();
    }
    play
}

fn hide(play: &mut Play, mode: i64) {
    command(
        play,
        b"MOUSE",
        &[
            (b"MODE", mode),
            (b"TIME", 25),
            (b"MOVE", 0),
            (b"CLICK", 0),
            (b"WHEEL", 0),
        ],
    );
    if mode == 1 {
        // A held key starts the interval in every version.
        assert!(!play.pointer.hidden(
            100,
            PointerInput {
                key: true,
                ..PointerInput::default()
            }
        ));
        assert!(play.pointer.hidden(126, PointerInput::default()));
    }
    assert!(play.pointer.hidden);
    for view in play.views.iter().flatten() {
        view.native.hide_cursor(true);
        assert_eq!(testing::client_cursor(&view.native), 0);
    }
}

fn confirm(play: &mut Play, owner: usize, answer: i32) {
    testing::answer_next_dialog(answer);
    testing::post_system_command(&play.views[owner].as_ref().unwrap().native, 0xf060);
    play.pump().unwrap();
    assert!(testing::take_dialog_call().is_some());
}

fn assert_visible(play: &Play) {
    assert!(!play.pointer.hidden);
    assert_eq!(play.pointer.idle_since, None);
}

#[test]
fn cancelled_confirmation_reveals_hidden_cursors_for_either_owner() {
    testing::on_hidden_desktop(|| {
        for owner in 0..=1 {
            for mode in [0, 1] {
                let mut play = play(555);
                hide(&mut play, mode);
                confirm(&mut play, owner, 7);
                assert!(!play.closed);
                assert_visible(&play);
                assert_eq!(play.pointer.mode, mode);
                assert!(!play.pointer.respond_to_move);
                assert!(!play.pointer.respond_to_click);
                assert!(!play.pointer.respond_to_wheel);
                // The original consumes its queued visibility change at input update.
                assert!(play.next_frame().unwrap().is_some());
                for view in play.views.iter().flatten() {
                    assert_eq!(
                        testing::client_cursor(&view.native),
                        testing::cursor_handle(&view.native)
                    );
                }
                assert!(testing::take_dialog_call().is_none());
            }
        }
    });
}

#[test]
fn cancelled_confirmation_restarts_an_expired_auto_hide_interval() {
    testing::on_hidden_desktop(|| {
        let mut play = play(555);
        hide(&mut play, 1);
        confirm(&mut play, 0, 7);
        assert_visible(&play);
        assert!(!play.pointer.hidden(200, PointerInput::default()));
        assert!(!play.pointer.hidden(225, PointerInput::default()));
        assert!(play.pointer.hidden(226, PointerInput::default()));
    });
}

#[test]
fn confirmation_keeps_a_visible_cursors_existing_auto_hide_interval() {
    testing::on_hidden_desktop(|| {
        let mut play = play(555);
        command(&mut play, b"MOUSE", &[(b"MODE", 1), (b"TIME", 25)]);
        assert!(!play.pointer.hidden(100, PointerInput::default()));
        confirm(&mut play, 0, 7);
        assert_eq!(play.pointer.idle_since, Some(100));
        assert!(play.pointer.hidden(126, PointerInput::default()));
    });
}

#[test]
fn confirmation_reveals_hidden_cursors_for_every_dialog_result() {
    testing::on_hidden_desktop(|| {
        for answer in [0, 1, 2, 6, 7] {
            let mut play = play(555);
            hide(&mut play, 1);
            confirm(&mut play, 1, answer);
            assert_eq!(play.closed, answer != 7);
            assert_visible(&play);
        }
    });
}

#[test]
fn other_close_routes_keep_the_hidden_cursor_state() {
    testing::on_hidden_desktop(|| {
        for (owner, mode, direct) in [(0, 0, false), (0, 2, false), (1, 3, false), (0, 1, true)] {
            let mut play = play(555);
            command(
                &mut play,
                b"WINDOW",
                &[(b"NO", owner), (b"CLOSEMODE", mode)],
            );
            hide(&mut play, 1);
            let window = &play.views[owner as usize].as_ref().unwrap().native;
            if direct {
                testing::post_close(window);
            } else {
                testing::post_system_command(window, 0xf060);
            }
            play.pump().unwrap();
            assert!(play.pointer.hidden);
            assert_eq!(play.pointer.idle_since, Some(100));
            assert!(testing::take_dialog_call().is_none());
        }
        let mut play = play(555);
        hide(&mut play, 1);
        play.pump().unwrap();
        assert!(play.pointer.hidden);
        assert_eq!(play.pointer.idle_since, Some(100));
    });
}

#[test]
fn older_close_confirmations_keep_the_existing_hidden_cursor_state() {
    testing::on_hidden_desktop(|| {
        for version in [481, 500] {
            let mut play = play(version);
            hide(&mut play, 1);
            confirm(&mut play, 0, 7);
            assert!(!play.closed);
            assert!(play.pointer.hidden);
            assert_eq!(play.pointer.idle_since, Some(100));
        }
    });
}
