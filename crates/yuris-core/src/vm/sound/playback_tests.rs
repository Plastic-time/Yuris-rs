//! Playback rules that were compared with the original handlers and worker.

use super::regression::{Fixture, Recording, lines, string};
use crate::vm::{Fault, Stop};

const FILE: &[u8] = b"tone";

enum Step {
    Sound(&'static [u8], &'static [(&'static [u8], i64)]),
    File(&'static [u8], &'static [u8]),
    End(&'static [u8]),
    Wait(i64),
    Query(&'static [u8], &'static [&'static [u8]]),
}
use Step::*;

fn fixture(version: u32, steps: &[Step]) -> Fixture {
    let mut fixture = Fixture::new(version);
    for step in steps {
        match step {
            Sound(id, operands) => fixture.sound(id, operands),
            File(id, name) => fixture.file(id, name),
            End(id) => fixture.command(1, &[(b"ID", string(id), 3)]),
            Wait(millis) => fixture.wait(*millis),
            Query(id, fields) => {
                for field in *fields {
                    fixture.query(id, field);
                }
            }
        }
    }
    fixture
}

fn check(version: u32, steps: &[Step], expected: &[i64]) {
    let mut host = Recording::default();
    assert_eq!(
        fixture(version, steps).run(&mut host).unwrap(),
        Stop::End,
        "{version}"
    );
    let actual: Vec<_> = host
        .lines
        .iter()
        .map(|line| String::from_utf8_lossy(line).parse::<i64>().unwrap())
        .collect();
    assert_eq!(actual, expected, "{version}");
}

fn fault(version: u32, steps: &[Step]) -> Fault {
    let mut host = Recording::default();
    fixture(version, steps).run(&mut host).unwrap_err().fault
}

const MODERN: [u32; 4] = [290, 481, 500, 555];

#[test]
fn a_leaf_and_a_group_with_one_name_are_two_objects() {
    for version in MODERN {
        // The leaf's FILE and SOUNDEND leave the group and its members alone.
        check(
            version,
            &[
                Sound(b"v/", &[]),
                File(b"v/x", FILE),
                File(b"v", FILE),
                Sound(b"v", &[(b"PLAY", 1)]),
                Query(b"v/", &[b"EXIST"]),
                Query(b"v", &[b"PLAY"]),
                End(b"v"),
                Query(b"v", &[b"E"]),
                Query(b"v/", &[b"E"]),
                Query(b"v/x", &[b"EXIST"]),
                End(b"v/"),
                Query(b"v/x", &[b"EXIST"]),
            ],
            &[0, 1, 0, 1, 1, 0],
        );
        // The group's command and removal leave the leaf alone.
        check(
            version,
            &[
                File(b"v", FILE),
                Sound(b"v/", &[(b"E", 0)]),
                Query(b"v", &[b"E"]),
                Query(b"v/", &[b"E"]),
                File(b"v/x", FILE),
                End(b"v/"),
                Query(b"v", &[b"EXIST"]),
                Query(b"v/x", &[b"EXIST"]),
            ],
            &[1, 0, 1, 0],
        );
        // A group is not found under the leaf's name.
        check(
            version,
            &[
                Sound(b"v/", &[]),
                End(b"v"),
                Query(b"v/", &[b"E"]),
                Query(b"v", &[b"E"]),
            ],
            &[1, 0],
        );
        // Pausing the leaf does not pause the group's members.
        check(
            version,
            &[
                Sound(b"v/", &[]),
                File(b"v", FILE),
                File(b"v/x", FILE),
                Sound(b"v/x", &[(b"PLAY", 1)]),
                Sound(b"v", &[(b"PAUSE", 1)]),
                Wait(40),
                Query(b"v/x", &[b"TIME"]),
            ],
            &[40],
        );
    }
}

#[test]
fn an_object_needs_every_parent_group() {
    for version in MODERN {
        for id in [b"m/x".as_slice(), b"m/n/x", b":t/x"] {
            let mut fixture = Fixture::new(version);
            fixture.file(id, FILE);
            assert!(
                matches!(
                    fixture.run(&mut Recording::default()).unwrap_err().fault,
                    Fault::Invalid("sound parent group")
                ),
                "{version}"
            );
        }
        assert!(matches!(
            fault(version, &[Sound(b"m/n/", &[])]),
            Fault::Invalid("sound parent group")
        ));
        // A leaf is not a parent.
        assert!(matches!(
            fault(version, &[File(b"m", FILE), File(b"m/x", FILE)]),
            Fault::Invalid("sound parent group")
        ));
        // Without FILE there is nothing to create, so no parent is needed.
        check(
            version,
            &[Sound(b"m/x", &[(b"PLAY", 1)]), Query(b"m/x", &[b"E"])],
            &[0],
        );
        check(
            version,
            &[
                Sound(b"m/", &[]),
                Sound(b"m/n/", &[]),
                File(b"m/n/x", FILE),
                Query(b"m/n/x", &[b"EXIST"]),
            ],
            &[1],
        );
    }
    // 247 cannot create any group.
    assert!(matches!(
        fault(247, &[File(b"m/x", FILE)]),
        Fault::Invalid("sound parent group")
    ));
}

#[test]
fn pitch_lasts_as_long_as_the_buffer_it_was_set_on() {
    let pitch = [(b"PITCH".as_slice(), 512), (b"LOOP", 1), (b"PLAY", 1)];
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"b", b"tone44k");
        // 1.5 times 1000 ms.
        fixture.sound(b"b", &pitch);
        fixture.wait(660);
        fixture.query(b"b", b"PLAY");
        fixture.wait(20);
        fixture.query(b"b", b"PLAY");
        // A replay builds a new buffer at the source's rate. The stored value
        // does not change.
        fixture.sound(b"b", &[(b"LOOP", 1), (b"PLAY", 1)]);
        fixture.wait(900);
        fixture.query(b"b", b"TIME");
        fixture.query(b"b", b"PITCH");
        // Setting it again reaches the new buffer.
        fixture.sound(b"b", &[(b"PITCH", 512)]);
        fixture.wait(20);
        fixture.wait(20);
        fixture.query(b"b", b"PLAY");
        fixture.query(b"b", b"TIME");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        // The worker takes the change at its next pass, 20 ms later.
        assert_eq!(host.lines, lines(&[1, 0, 900, 512, 1, 950]), "{version}");
    }
    // 247 has no PAUSE. A resumed buffer gets the stored pitch.
    for version in MODERN {
        let mut fixture = Fixture::new(version);
        fixture.file(b"b", b"tone44k");
        fixture.sound(b"b", &pitch);
        fixture.wait(1000);
        fixture.sound(b"b", &[(b"LOOP", 1), (b"PLAY", 1)]);
        fixture.wait(100);
        fixture.sound(b"b", &[(b"PAUSE", 1)]);
        fixture.sound(b"b", &[(b"PAUSE", 0)]);
        fixture.wait(200);
        fixture.query(b"b", b"TIME");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, lines(&[400]), "{version}");
    }
    // FILE starts again from 256, also when the old buffer had another pitch.
    for version in [247, 290, 481, 500, 555] {
        check(
            version,
            &[
                File(b"b", b"tone44k"),
                Sound(b"b", &[(b"PITCH", 512), (b"PLAY", 1)]),
                Wait(40),
                File(b"b", b"tone44k"),
                Sound(b"b", &[(b"PLAY", 1)]),
                Wait(100),
                Query(b"b", &[b"TIME", b"PITCH"]),
            ],
            &[100, 256],
        );
    }
}

#[test]
fn volume_is_ignored_in_state_zero_only_in_247() {
    for version in [247, 290, 481, 500, 555] {
        let (faded, kept) = match version {
            247 => (0, 0),
            290 => (0, 77),
            _ => (256, 77),
        };
        check(
            version,
            &[
                File(b"v", FILE),
                Sound(b"v", &[(b"PLAY", 1)]),
                Wait(20),
                Sound(b"v", &[(b"PLAY", 0), (b"FADE", 11)]),
                Wait(60),
                Query(b"v", &[b"VOLUME"]),
                Sound(b"v", &[(b"VOLUME", 77)]),
                Wait(20),
                Query(b"v", &[b"VOLUME"]),
                // E queues the current volume, which changes nothing here.
                Sound(b"v", &[(b"E", 1)]),
                Wait(20),
                Query(b"v", &[b"VOLUME"]),
                // The new target is lost too, so the replay stays silent.
                Sound(b"v", &[(b"VOLUME", 200), (b"PLAY", 1)]),
                Wait(40),
                Query(b"v", &[b"VOLUME"]),
            ],
            &[faded, kept, kept, if version == 247 { 0 } else { 200 }],
        );
        // A loaded source takes it.
        check(
            version,
            &[
                File(b"v", FILE),
                Sound(b"v", &[(b"VOLUME", 77)]),
                Wait(20),
                Query(b"v", &[b"VOLUME"]),
            ],
            &[77],
        );
    }
}

#[test]
fn a_loop_keeps_restart_beyond_end_in_the_old_versions() {
    for version in [247, 290] {
        // The setter keeps the value, so every later pass ends at once.
        check(
            version,
            &[
                File(b"v", b"tone44k"),
                Sound(b"v", &[(b"RESTART", 1400), (b"PLAY", 1)]),
                Wait(5000),
                Query(b"v", &[b"RESTART", b"TIME", b"LOOPCOUNT"]),
            ],
            &[1400, 1400, 201],
        );
    }
    for version in [481, 500, 555] {
        // The first pass that reaches END clears RESTART.
        check(
            version,
            &[
                File(b"v", b"tone44k"),
                Sound(b"v", &[(b"RESTART", 800), (b"END", 700), (b"PLAY", 1)]),
                Wait(720),
                Query(b"v", &[b"RESTART", b"TIME", b"LOOPCOUNT"]),
            ],
            &[0, 20, 1],
        );
    }
}

#[test]
fn moving_end_before_the_decoder_ends_its_pass() {
    for version in [247, 290, 481, 500, 555] {
        // The ring already holds at least 500 ms.
        check(
            version,
            &[
                File(b"v", b"tone44k"),
                Sound(b"v", &[(b"LOOP", 1), (b"PLAY", 1)]),
                Wait(40),
                Sound(b"v", &[(b"END", 367)]),
                Wait(310),
                Query(b"v", &[b"PLAY"]),
                Wait(40),
                Query(b"v", &[b"PLAY"]),
            ],
            &[1, 0],
        );
        // With repeats left the next pass starts at RESTART.
        check(
            version,
            &[
                File(b"v", b"tone44k"),
                Sound(b"v", &[(b"LOOP", 3), (b"PLAY", 1)]),
                Wait(40),
                Sound(b"v", &[(b"END", 367)]),
                Wait(5000),
                Query(b"v", &[b"PLAY"]),
            ],
            &[0],
        );
    }
}

#[test]
fn play_keeps_the_time_of_an_earlier_pause() {
    check(
        555,
        &[
            File(b"v", b"tone44k"),
            Sound(b"v", &[(b"PLAY", 1)]),
            Wait(110),
            Sound(b"v", &[(b"PAUSE", 1)]),
            // The pause counts the time since the last update.
            Query(b"v", &[b"TIME"]),
            Wait(300),
            // The paused buffer is gone, and FILE keeps the pause time.
            File(b"v", b"tone44k"),
            Sound(b"v", &[(b"PLAY", 1), (b"FADE", 1000)]),
            Wait(200),
            Sound(b"v", &[(b"PAUSE", 0)]),
            Wait(500),
            Query(b"v", &[b"VOLUME"]),
        ],
        // The fade's start moved by the 500 ms since the pause.
        &[110, 51],
    );
}

#[test]
fn a_released_sibling_stops_the_ones_after_it() {
    let steps: &[Step] = &[
        Sound(b"g/", &[]),
        File(b"g/x", FILE),
        Sound(b"g/h/", &[]),
        File(b"g/h/z", FILE),
        File(b"g/y", FILE),
        File(b"other", FILE),
        Sound(b"g/x", &[(b"PLAY", 1)]),
        Wait(100),
        // This releases x's buffer. y and z start while the group is paused.
        Sound(b"g/", &[(b"PAUSE", 1)]),
        Sound(b"g/y", &[(b"LOOP", 1), (b"PLAY", 1)]),
        Sound(b"g/h/z", &[(b"LOOP", 1), (b"PLAY", 1)]),
        Sound(b"other", &[(b"LOOP", 1), (b"PLAY", 1)]),
        Wait(400),
        Query(b"other", &[b"TIME"]),
        Wait(2600),
        Query(b"g/x", &[b"PLAY", b"TIME"]),
        Query(b"g/y", &[b"PLAY", b"TIME"]),
        Query(b"g/h/z", &[b"PLAY", b"TIME"]),
        Query(b"other", &[b"PLAY"]),
    ];
    for version in [481, 500, 555] {
        check(version, steps, &[400, 1, 100, 1, 0, 1, 0, 0]);
    }
    // 290 adds new objects in front, so x comes last and stops nothing.
    check(290, steps, &[400, 1, 100, 0, 0, 0, 0, 0]);
    let reversed: &[Step] = &[
        Sound(b"g/", &[]),
        File(b"g/y", FILE),
        File(b"g/x", FILE),
        Sound(b"g/x", &[(b"PLAY", 1)]),
        Wait(100),
        Sound(b"g/", &[(b"PAUSE", 1)]),
        Sound(b"g/y", &[(b"LOOP", 1), (b"PLAY", 1)]),
        Wait(3000),
        Query(b"g/y", &[b"PLAY", b"TIME"]),
    ];
    check(290, reversed, &[1, 0]);
    for version in [481, 500, 555] {
        check(version, reversed, &[0, 0]);
    }
}

#[test]
fn a_stopping_sound_does_not_count_its_last_update() {
    for version in [247, 290, 481, 500, 555] {
        // The fade ends before the same update reads the cursor.
        check(
            version,
            &[
                File(b"v", FILE),
                Sound(b"v", &[(b"PLAY", 1)]),
                Wait(100),
                Sound(b"v", &[(b"PLAY", 0), (b"FADE", 10)]),
                Wait(100),
                Query(b"v", &[b"PLAY", b"TIME"]),
            ],
            &[0, 120],
        );
        // A missing replacement stops the sound between two updates.
        check(
            version,
            &[
                File(b"v", FILE),
                Sound(b"v", &[(b"PLAY", 1)]),
                Wait(115),
                File(b"v", b"absent"),
                Query(b"v", &[b"PLAY", b"TIME"]),
            ],
            &[0, 100],
        );
    }
}

#[test]
fn frequent_synchronous_commands_do_not_hold_up_the_worker() {
    for version in [247, 290, 481, 500, 555] {
        let mut steps = vec![
            File(b"w", FILE),
            File(b"v", FILE),
            Sound(b"v", &[(b"LOOP", 1), (b"PLAY", 1)]),
        ];
        for _ in 0..100 {
            steps.push(Wait(10));
            steps.push(File(b"w", FILE));
        }
        steps.push(Query(b"v", &[b"PLAY"]));
        check(version, &steps, &[0]);
    }
}

#[test]
fn commands_that_wait_for_nothing_do_not_hold_up_the_worker() {
    // SOUNDEND of an unknown ID returns without queueing anything (247
    // `0x427a00..0x427a08`, 555 `0x44ea30..0x44ea49`). FILE queues no clear
    // for an object in state zero (555 `0x44db7c`) and returns when the
    // lookup fails (555 `0x44dc4a`). Neither waits, so the worker keeps its
    // schedule. The values come from the original handlers and worker.
    for version in [247, 290, 481, 500, 555] {
        for end in [true, false] {
            let mut steps = vec![
                File(b"v", b"tone44k"),
                Sound(b"v", &[(b"VOLUME", 0)]),
                Sound(b"v", &[(b"VOLUME", 256), (b"PLAY", 1), (b"FADE", 1000)]),
            ];
            for _ in 0..30 {
                steps.push(Wait(10));
                steps.push(if end {
                    End(b"absent")
                } else {
                    File(b"other", b"absent")
                });
            }
            steps.push(Query(b"v", &[b"VOLUME", b"TIME"]));
            check(version, &steps, &[76, 300]);
        }
        let mut steps = vec![
            File(b"v", b"tone44k"),
            Sound(b"v", &[(b"LOOP", 1), (b"PLAY", 1)]),
        ];
        for step in 0..150 {
            steps.push(Wait(10));
            steps.push(End(b"absent"));
            if step == 89 {
                steps.push(Query(b"v", &[b"PLAY", b"TIME"]));
            }
        }
        steps.push(Query(b"v", &[b"PLAY", b"TIME"]));
        check(version, &steps, &[1, 900, 0, 0]);
    }
}

#[test]
fn freeing_silent_objects_keeps_the_worker_schedule() {
    // SOUNDEND leaves the clear of an object that does not play in the
    // queue, and the worker consumes it at the pass it would run anyway. The
    // fade therefore moves as if no command came. The levels come from the
    // original handlers and worker.
    for version in [247, 290, 481, 500, 555] {
        for noise in 0..3 {
            if noise == 2 && version == 247 {
                continue;
            }
            let mut steps = vec![
                File(b"v", b"tone44k"),
                Sound(b"v", &[(b"VOLUME", 0)]),
                Sound(b"v", &[(b"VOLUME", 256), (b"PLAY", 1), (b"FADE", 1000)]),
            ];
            for step in 1..=20 {
                steps.push(Wait(10));
                match noise {
                    1 => steps.extend([File(b"silent", b"absent"), End(b"silent")]),
                    2 => steps.extend([Sound(b"group/", &[]), End(b"group/")]),
                    _ => {}
                }
                if step >= 10 {
                    steps.push(Query(b"v", &[b"VOLUME"]));
                }
            }
            check(
                version,
                &steps,
                &[25, 25, 30, 30, 35, 35, 40, 40, 46, 46, 51],
            );
        }
    }
}

#[test]
fn an_operation_that_nothing_waits_for_keeps_the_worker_schedule() {
    // The worker passes at 20 and 40 ms. VOLUME at 25 ms waits for the pass
    // at 40 ms, and the pass after it comes at 60 ms. The levels and the time
    // come from the original handlers and worker. 247 (`0x40d715`) and 290
    // (`0x40d7f1`) always sleep 20 ms, so their passes never moved earlier;
    // their cases keep it that way.
    for version in [247, 290, 481, 500, 555] {
        check(
            version,
            &[
                File(b"v", b"tone44k"),
                Sound(b"v", &[(b"PLAY", 1)]),
                Wait(25),
                Sound(b"v", &[(b"VOLUME", 100)]),
                Wait(5),
                Query(b"v", &[b"VOLUME"]),
                Wait(20),
                Query(b"v", &[b"VOLUME", b"TIME"]),
            ],
            &[256, 100, 40],
        );
    }
}

#[test]
fn a_resume_at_or_beyond_end_starts_again_only_from_481() {
    for version in MODERN {
        // At 1.5 times the speed, 670 ms reaches 1004 ms of 1000.
        check(
            version,
            &[
                File(b"v", b"tone44k"),
                Sound(b"v", &[(b"PITCH", 512), (b"PLAY", 1)]),
                Wait(670),
                Sound(b"v", &[(b"PAUSE", 1)]),
                Query(b"v", &[b"TIME"]),
                Sound(b"v", &[(b"PAUSE", 0)]),
                Query(b"v", &[b"START", b"TIME"]),
            ],
            if version == 290 {
                // The seek replaces a time at or beyond TOTALTIME.
                &[1004, 1004, 990]
            } else {
                &[1004, 0, 0]
            },
        );
    }
}

#[test]
fn a_source_loaded_during_a_pause_blocks_the_resume_in_555() {
    check(
        555,
        &[
            File(b"v", b"tone44k"),
            Sound(b"v", &[(b"PLAY", 1)]),
            Wait(100),
            Sound(b"v", &[(b"PAUSE", 1)]),
            File(b"v", b"tone44k"),
            Sound(b"v", &[(b"END", 900), (b"RESTART", 30), (b"PLAY", 1)]),
            Wait(200),
            // The new buffer kept playing, uncounted, and keeps playing.
            Query(b"v", &[b"TIME"]),
            // The resume forgot the counted cursor, so the natural end of
            // the pass that PAUSE waits for counts all of it.
            Sound(b"v", &[(b"PAUSE", 0)]),
            Query(b"v", &[b"PAUSE", b"PLAY", b"START", b"TIME"]),
            // The source was read before the buffer failed.
            Query(b"v", &[b"END", b"RESTART"]),
            Wait(20),
            Query(b"v", &[b"TIME"]),
        ],
        &[0, 0, 1, 0, 200, 1000, 30, 220],
    );
}

#[test]
fn a_failed_resume_leaves_the_rest_of_the_group_paused_in_555() {
    for late in [false, true] {
        let mut fixture = Fixture::new(555);
        fixture.sound(b"g/", &[]);
        fixture.file(b"g/x", b"tone44k");
        fixture.sound(b"g/h/", &[]);
        fixture.file(b"g/y", b"tone44k");
        // The tree visits z before y.
        fixture.file(b"g/h/z", b"tone44k");
        for id in [b"g/x".as_slice(), b"g/y", b"g/h/z"] {
            fixture.sound(id, &[(b"PLAY", 1)]);
        }
        fixture.wait(100);
        fixture.sound(b"g/", &[(b"PAUSE", 1)]);
        let mut host = Recording::default();
        if late {
            // The second of the three sources fails to load again.
            host.prepare_results = [true, true, true, true, false].into();
        } else {
            fixture.file(b"g/h/z", b"tone44k");
            fixture.sound(b"g/h/z", &[(b"PLAY", 1)]);
        }
        fixture.sound(b"g/", &[(b"PAUSE", 0)]);
        fixture.wait(40);
        fixture.query(b"g/x", b"TIME");
        fixture.query(b"g/y", b"PLAY");
        fixture.query(b"g/y", b"TIME");
        fixture.query(b"g/h/z", b"TIME");
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        let z = if late { 0 } else { 40 };
        assert_eq!(host.lines, lines(&[140, 1, 100, z]), "{late}");
    }
}

#[test]
fn a_resume_before_the_first_play_keeps_the_worker_running() {
    // PAUSE=1 before PLAY=1 keeps the buffer that FILE created. The resume
    // in 290, 481 and 500 then finds that buffer and returns a fatal code,
    // which ends the native worker thread (290 `0x40e6d3..0x40e6dc`, 481
    // `0x423116..0x42311f`, 500 `0x418529..0x418536`). Headless playback
    // keeps the worker and starts the sound from its time. The 555 values
    // come from the original, which resumes it.
    for version in MODERN {
        check(
            version,
            &[
                File(b"v", FILE),
                Sound(b"v", &[(b"PAUSE", 1)]),
                Sound(b"v", &[(b"PLAY", 1)]),
                Wait(100),
                Query(b"v", &[b"PAUSE", b"PLAY", b"TIME"]),
                Sound(b"v", &[(b"PAUSE", 0)]),
                Query(b"v", &[b"PAUSE", b"PLAY", b"TIME"]),
                Wait(100),
                Query(b"v", &[b"PAUSE", b"PLAY", b"TIME"]),
            ],
            if version == 555 {
                &[1, 1, 0, 0, 1, 100, 0, 1, 200]
            } else {
                &[1, 1, 0, 0, 1, 0, 0, 1, 100]
            },
        );
    }
}
