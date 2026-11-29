//! Playback rules that were compared with the original handlers and worker.

use super::regression::{Fixture, Recording, string};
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
