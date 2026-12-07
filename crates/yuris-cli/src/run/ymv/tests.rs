use super::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use yuris_core::vm::{Site, VisualCommand, VisualOperand, VisualResult};
use yuris_host::Bitmap;

use crate::run::ymv_support as support;

struct Harness {
    root: PathBuf,
    global: Global,
    graphics: Graphics,
    layers: Layers,
    assets: Assets,
}

impl Harness {
    fn new(version: u32) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = loop {
            let path = std::env::temp_dir().join(format!(
                "yuris-ymv-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create fixture directory: {error}"),
            }
        };
        let a = support::movie(
            1,
            &[
                (
                    support::jpeg((9, 3), &[33, 97, 171]),
                    support::jpeg((9, 3), &[255]),
                ),
                (
                    support::jpeg((9, 3), &[203, 51, 87]),
                    support::jpeg((9, 3), &[255]),
                ),
            ],
        );
        let b = support::movie(0, &[(support::jpeg((7, 5), &[61, 113, 191]), Vec::new())]);
        fs::write(root.join("a.ymv"), a).unwrap();
        fs::write(root.join("b.ymv"), b).unwrap();
        fs::write(root.join("bad.ymv"), b"YSMV").unwrap();
        let mut graphics = Graphics::new((17, 11), BTreeMap::new()).unwrap();
        graphics.script_version(version);
        for name in ["p", "q"] {
            let layer = graphics.scene.get_mut(name, 0, true).unwrap().unwrap();
            layer.bitmap = Some(Bitmap::solid(1, 1, [11, 23, 47, 255]).unwrap());
            layer.position = (2, 1);
            layer.z = 17;
        }
        let assets = Assets::new(&root).unwrap();
        Self {
            root,
            global: Global::default(),
            graphics,
            layers: Layers::default(),
            assets,
        }
    }

    fn run(
        &mut self,
        version: u32,
        id: Option<&str>,
        operation: YmvOperation<'_>,
    ) -> io::Result<Option<YmvInfo>> {
        self.global
            .command(
                version,
                id.map(|id| YmvTarget {
                    id: id.as_bytes(),
                    number: None,
                }),
                operation,
                (&mut self.assets, false),
                Some(&mut self.graphics),
                &mut self.layers,
            )
            .map(|outcome| outcome.info)
    }

    fn color(&self, id: &str) -> [u8; 4] {
        let bitmap = self
            .graphics
            .scene
            .get(id, 0)
            .unwrap()
            .bitmap
            .as_ref()
            .unwrap();
        match bitmap {
            Bitmap::Solid { color, .. } => *color,
            Bitmap::Image { pixels, .. } => pixels.get_pixel(0, 0).0,
        }
    }

    fn cg(
        &mut self,
        command: &[u8],
        strings: &[(&'static [u8], &str)],
        numbers: &[(&'static [u8], i64)],
    ) {
        let mut operands = strings
            .iter()
            .map(|(name, value)| {
                VisualOperand::new(name, VisualResult::Text(value.as_bytes().to_vec()))
            })
            .collect::<Vec<_>>();
        operands.extend(
            numbers
                .iter()
                .map(|(name, value)| VisualOperand::new(name, VisualResult::Integer(*value))),
        );
        let command = VisualCommand {
            name: command,
            operands,
        };
        self.graphics
            .command(
                Site {
                    script: 0,
                    offset: 0,
                    line: 0,
                    opcode: 0,
                },
                &command,
                &mut self.assets,
            )
            .unwrap();
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn ymv_load_is_separate_from_drawing_and_end_preserves_the_image() {
    for version in [481, 500, 555] {
        let mut h = Harness::new(version);
        h.run(version, Some("p"), YmvOperation::Load(b"a.ymv"))
            .unwrap();
        assert_eq!(h.color("p"), [11, 23, 47, 255]);
        assert_eq!(
            h.run(version, Some("p"), YmvOperation::Info)
                .unwrap()
                .unwrap()
                .frames,
            2
        );
        h.run(version, Some("p"), YmvOperation::Frame(i32::MAX))
            .unwrap();
        assert_eq!(h.color("p"), [203, 51, 87, 255]);
        h.run(version, Some("p"), YmvOperation::End).unwrap();
        assert_eq!(h.color("p"), [203, 51, 87, 255]);
        let layer = h.graphics.scene.get("p", 0).unwrap();
        assert_eq!(
            (
                layer.position,
                layer.z,
                layer.bitmap.as_ref().unwrap().size()
            ),
            ((2, 1), 17, (9, 3))
        );
        h.run(version, Some("p"), YmvOperation::Frame(0)).unwrap();
        assert_eq!(h.color("p"), [203, 51, 87, 255]);
        let ended = h.run(version, Some("p"), YmvOperation::Info).unwrap();
        assert_eq!(
            ended,
            (version == 500).then_some(YmvInfo {
                frames: 0,
                width: 9,
                height: 3,
                fps: 31
            })
        );
    }
}

#[test]
fn ymv_replacement_failure_has_versioned_release_order() {
    for version in [481, 500, 555] {
        for failed in [b"missing.ymv".as_slice(), b"bad.ymv"] {
            let mut h = Harness::new(version);
            h.run(version, Some("p"), YmvOperation::Load(b"a.ymv"))
                .unwrap();
            h.run(version, Some("p"), YmvOperation::Frame(0)).unwrap();
            assert!(
                h.run(version, Some("p"), YmvOperation::Load(failed))
                    .is_err()
            );
            let metadata = h
                .run(version, Some("p"), YmvOperation::Info)
                .unwrap()
                .unwrap();
            assert_eq!(
                (
                    metadata.frames,
                    metadata.width,
                    metadata.height,
                    metadata.fps
                ),
                (if version == 500 { 0 } else { 2 }, 9, 3, 31)
            );
            h.run(version, Some("p"), YmvOperation::Frame(1)).unwrap();
            assert_eq!(
                h.color("p"),
                if version == 500 {
                    [33, 97, 171, 255]
                } else {
                    [203, 51, 87, 255]
                }
            );
        }
    }
}

#[test]
fn ymv_a_file_without_an_image_is_read_and_dropped() {
    // 481 and 555 read the file, then crash attaching it to no image.
    for version in [481, 555] {
        let mut h = Harness::new(version);
        h.run(version, Some("p"), YmvOperation::Load(b"a.ymv"))
            .unwrap();
        // Only a missing file is an error, as in the engine.
        assert!(
            h.run(version, None, YmvOperation::Load(b"missing.ymv"))
                .is_err()
        );
        h.run(version, None, YmvOperation::Load(b"b.ymv")).unwrap();
        h.run(version, None, YmvOperation::Load(b"bad.ymv"))
            .unwrap();
        let info = h.run(version, Some("p"), YmvOperation::Info).unwrap();
        assert_eq!(info.unwrap().frames, 2, "{version}");
        assert_eq!(h.run(version, Some("q"), YmvOperation::Info).unwrap(), None);
    }
}

#[test]
fn ymv_global_source_can_draw_into_two_existing_layers() {
    let mut h = Harness::new(500);
    assert_eq!(
        h.run(500, None, YmvOperation::Info).unwrap(),
        Some(YmvInfo::default())
    );
    h.run(500, None, YmvOperation::Load(b"a.ymv")).unwrap();
    h.run(500, Some("p"), YmvOperation::Frame(0)).unwrap();
    h.run(500, Some("q"), YmvOperation::Frame(1)).unwrap();
    assert_eq!(h.color("p"), [33, 97, 171, 255]);
    assert_eq!(h.color("q"), [203, 51, 87, 255]);
    h.cg(b"CGEND", &[(b"ID", "p")], &[]);
    assert_eq!(
        h.run(500, None, YmvOperation::Info)
            .unwrap()
            .unwrap()
            .frames,
        2
    );
    h.run(500, None, YmvOperation::End).unwrap();
    assert_eq!(h.color("q"), [203, 51, 87, 255]);
    assert!(h.run(500, Some("absent"), YmvOperation::Info).is_err());
}

#[test]
fn ymv_copy_keeps_destination_attachment_swap_moves_it_and_cg_file_keeps_it() {
    for version in [481, 555] {
        for operation in [b"COPY".as_slice(), b"COPY2"] {
            let mut h = Harness::new(version);
            h.run(version, Some("p"), YmvOperation::Load(b"a.ymv"))
                .unwrap();
            h.run(version, Some("q"), YmvOperation::Load(b"b.ymv"))
                .unwrap();
            h.run(version, Some("p"), YmvOperation::Frame(0)).unwrap();
            h.cg(b"CGACT", &[(b"ID", "p"), (b"ID2", "q")], &[(operation, 1)]);
            assert_eq!(h.color("q"), [33, 97, 171, 255]);
            assert_eq!(
                h.run(version, Some("q"), YmvOperation::Info)
                    .unwrap()
                    .unwrap()
                    .frames,
                1
            );
            h.cg(b"CG", &[(b"ID", "q"), (b"FILE", "")], &[]);
            assert_eq!(
                h.run(version, Some("q"), YmvOperation::Info)
                    .unwrap()
                    .unwrap()
                    .frames,
                1
            );
            h.run(version, Some("q"), YmvOperation::Frame(0)).unwrap();
            assert_eq!(h.color("q"), [61, 113, 191, 255]);
            h.cg(b"CGACT", &[(b"ID", "p"), (b"ID2", "q")], &[(b"SWAP", 1)]);
            assert_eq!(
                h.run(version, Some("p"), YmvOperation::Info)
                    .unwrap()
                    .unwrap()
                    .frames,
                1
            );
            assert_eq!(
                h.run(version, Some("q"), YmvOperation::Info)
                    .unwrap()
                    .unwrap()
                    .frames,
                2
            );
            h.run(version, Some("p"), YmvOperation::Frame(-1)).unwrap();
            h.run(version, Some("q"), YmvOperation::Frame(99)).unwrap();
            assert_eq!(h.color("p"), [61, 113, 191, 255]);
            assert_eq!(h.color("q"), [203, 51, 87, 255]);
            h.cg(b"CGEND", &[(b"ID", "q")], &[]);
            h.cg(b"CG", &[(b"ID", "q"), (b"FILE", "")], &[]);
            assert_eq!(h.run(version, Some("q"), YmvOperation::Info).unwrap(), None);
        }
    }
}

#[test]
fn ymv_a_copy_into_a_new_image_starts_without_a_source() {
    for version in [481, 555] {
        for operation in [b"COPY".as_slice(), b"COPY2"] {
            let mut h = Harness::new(version);
            h.run(version, Some("p"), YmvOperation::Load(b"a.ymv"))
                .unwrap();
            h.run(version, Some("p"), YmvOperation::Frame(0)).unwrap();
            h.cg(
                b"CGACT",
                &[(b"ID", "p"), (b"ID2", "new")],
                &[(operation, 1)],
            );
            assert_eq!(h.color("new"), [33, 97, 171, 255]);
            assert_eq!(
                h.run(version, Some("new"), YmvOperation::Info).unwrap(),
                None
            );
        }
    }
}

#[test]
fn ymv_a_number_after_a_group_name_selects_an_image() {
    for version in [481, 555] {
        let mut h = Harness::new(version);
        h.graphics.scene.get_mut("set/", 0, true).unwrap();
        h.cg(b"CG", &[(b"ID", "set/"), (b"FILE", "")], &[(b"IDNO", 2)]);
        let mut load = |number| {
            let target = YmvTarget {
                id: b"set/",
                number,
            };
            h.global.command(
                version,
                Some(target),
                YmvOperation::Load(b"a.ymv"),
                (&mut h.assets, false),
                Some(&mut h.graphics),
                &mut h.layers,
            )
        };
        assert!(load(None).is_err(), "{version}");
        assert!(load(Some(2)).is_ok(), "{version}");
    }
}

#[test]
fn ymv_a_decoded_frame_counts_once_while_shown_and_still_after_it_is_replaced() {
    for version in [481, 555] {
        let mut h = Harness::new(version);
        h.run(version, Some("p"), YmvOperation::Load(b"a.ymv"))
            .unwrap();
        let loaded = h.graphics.scene.bitmap_bytes();
        h.run(version, Some("p"), YmvOperation::Frame(0)).unwrap();
        assert_eq!(h.graphics.scene.bitmap_bytes(), loaded + 9 * 3 * 4);
        let layer = h.graphics.scene.get_mut("p", 0, false).unwrap().unwrap();
        layer.bitmap = None;
        assert_eq!(h.graphics.scene.bitmap_bytes(), loaded + 9 * 3 * 4);
        h.run(version, Some("p"), YmvOperation::End).unwrap();
        assert_eq!(h.graphics.scene.bitmap_bytes(), 0);
    }
}

#[test]
fn ymv_retained_sources_have_a_limit_in_both_hosts() {
    // The source alone is below the limit, two of them are above it.
    let mut movie = support::movie(0, &[(support::jpeg((7, 5), &[61, 113, 191]), Vec::new())]);
    movie.resize(RETAINED_LIMIT / 2 + 1, 0);
    for drawing in [false, true] {
        for version in [481, 555] {
            let mut h = Harness::new(version);
            fs::write(h.root.join("large.ymv"), &movie).unwrap();
            let mut results = Vec::new();
            for name in [b"p".as_slice(), b"q"] {
                let change = yuris_core::vm::LayerChange {
                    create: true,
                    ..Default::default()
                };
                let change = yuris_core::vm::LayerOperation::Change(change);
                h.layers.apply(name, 0, change, (1, 1)).unwrap();
                let result = h.global.command(
                    version,
                    Some(YmvTarget {
                        id: name,
                        number: None,
                    }),
                    YmvOperation::Load(b"large.ymv"),
                    (&mut h.assets, false),
                    drawing.then_some(&mut h.graphics),
                    &mut h.layers,
                );
                results.push(result.is_ok());
            }
            assert_eq!(results, [true, false], "{version} {drawing}");
        }
        // Version 500 keeps its one source outside the layers.
        let mut h = Harness::new(500);
        fs::write(h.root.join("large.ymv"), &movie).unwrap();
        let mut large = movie.clone();
        large.resize(RETAINED_LIMIT + 1, 0);
        fs::write(h.root.join("larger.ymv"), large).unwrap();
        for (file, fits) in [(b"large.ymv".as_slice(), true), (b"larger.ymv", false)] {
            let result = h.global.command(
                500,
                None,
                YmvOperation::Load(file),
                (&mut h.assets, false),
                drawing.then_some(&mut h.graphics),
                &mut h.layers,
            );
            assert_eq!(result.is_ok(), fits, "{drawing}");
        }
    }
}

fn alpha_snapshot(harness: &Harness) -> ((i64, i64), bool, Vec<u8>) {
    let bitmap = harness
        .graphics
        .scene
        .get("p", 0)
        .unwrap()
        .bitmap
        .as_ref()
        .unwrap();
    let mut image = bitmap.clone();
    (
        bitmap.size(),
        bitmap.has_alpha(),
        image.pixels_mut().unwrap().as_raw().to_vec(),
    )
}

fn old_alpha_harness(version: u32) -> Harness {
    let mut harness = Harness::new(version);
    fs::write(
        harness.root.join("old-alpha.ymv"),
        support::movie(
            1,
            &[(
                support::jpeg((9, 3), &[11, 23, 47]),
                support::jpeg((9, 3), &[81]),
            )],
        ),
    )
    .unwrap();
    harness
        .run(version, Some("p"), YmvOperation::Load(b"old-alpha.ymv"))
        .unwrap();
    harness
        .run(version, Some("p"), YmvOperation::Frame(0))
        .unwrap();
    let old = alpha_snapshot(&harness);
    assert_eq!(old.0, (9, 3));
    assert!(old.1);
    assert!(
        old.2
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| *pixel == [11, 23, 47, 81])
    );
    harness
}

#[test]
fn ymv_alpha_mode_zero_rewrites_old_alpha_on_same_and_resized_frames() {
    for version in [481, 500, 555] {
        for size in [(9, 3), (7, 5)] {
            let mut harness = old_alpha_harness(version);
            fs::write(
                harness.root.join("next-alpha.ymv"),
                support::movie(0, &[(support::jpeg(size, &[61, 113, 191]), Vec::new())]),
            )
            .unwrap();
            harness
                .run(version, Some("p"), YmvOperation::Load(b"next-alpha.ymv"))
                .unwrap();
            harness
                .run(version, Some("p"), YmvOperation::Frame(0))
                .unwrap();
            let next = alpha_snapshot(&harness);
            assert_eq!(next.0, (i64::from(size.0), i64::from(size.1)), "{version}");
            assert!(!next.1, "{version} mode0 flag {size:?}");
            assert!(
                next.2
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| *pixel == [61, 113, 191, 255]),
                "{version} mode0 failed to overwrite old alpha {size:?}"
            );
        }
    }
}

#[test]
fn ymv_alpha_nonzero_modes_replace_every_old_alpha_but_only_mode_one_marks_it() {
    for version in [481, 500, 555] {
        for size in [(9, 3), (7, 5)] {
            for mode in [1, 2, u32::MAX] {
                let mut harness = old_alpha_harness(version);
                fs::write(
                    harness.root.join("next-alpha.ymv"),
                    support::movie(
                        mode,
                        &[(
                            support::jpeg(size, &[61, 113, 191]),
                            support::jpeg(size, &[37]),
                        )],
                    ),
                )
                .unwrap();
                harness
                    .run(version, Some("p"), YmvOperation::Load(b"next-alpha.ymv"))
                    .unwrap();
                harness
                    .run(version, Some("p"), YmvOperation::Frame(0))
                    .unwrap();
                let next = alpha_snapshot(&harness);
                assert_eq!(next.0, (i64::from(size.0), i64::from(size.1)), "{version}");
                assert_eq!(next.1, mode == 1, "{version} mode{mode} flag {size:?}");
                assert!(
                    next.2
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|pixel| *pixel == [61, 113, 191, 37]),
                    "{version} mode{mode} failed to overwrite old alpha {size:?}"
                );
            }
        }
    }
}

#[test]
fn ymv_alpha_bad_or_nonmono_mask_keeps_the_complete_previous_host_bitmap() {
    for version in [481, 500, 555] {
        for size in [(9, 3), (7, 5)] {
            for mode in [1, 2, u32::MAX] {
                for (kind, mask) in [
                    ("damaged", vec![0, 0]),
                    ("nonmono", support::jpeg(size, &[17, 31, 53])),
                ] {
                    let mut harness = old_alpha_harness(version);
                    let before = alpha_snapshot(&harness);
                    fs::write(
                        harness.root.join("next-alpha.ymv"),
                        support::movie(mode, &[(support::jpeg(size, &[61, 113, 191]), mask)]),
                    )
                    .unwrap();
                    harness
                        .run(version, Some("p"), YmvOperation::Load(b"next-alpha.ymv"))
                        .unwrap();
                    assert!(
                        harness
                            .run(version, Some("p"), YmvOperation::Frame(0))
                            .is_err(),
                        "{version} mode{mode} accepted {kind} mask {size:?}"
                    );
                    // This is the host's atomic error boundary. Native IJG
                    // partial writes and nonlocal error jumps are not emulated.
                    assert!(
                        alpha_snapshot(&harness) == before,
                        "{version} mode{mode} {kind} mask replaced the prior bitmap {size:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn ymv_frame_write_signal_excludes_metadata_and_includes_cached_frames() {
    for version in [481, 500, 555] {
        let mut harness = Harness::new(version);
        let mut drawn = |operation| {
            harness
                .global
                .command(
                    version,
                    Some(YmvTarget {
                        id: b"p",
                        number: None,
                    }),
                    operation,
                    (&mut harness.assets, false),
                    Some(&mut harness.graphics),
                    &mut harness.layers,
                )
                .unwrap()
                .frame_drawn
        };
        assert!(!drawn(YmvOperation::Frame(0)));
        assert!(!drawn(YmvOperation::Load(b"a.ymv")));
        assert!(drawn(YmvOperation::Frame(0)));
        assert!(drawn(YmvOperation::Frame(0)), "{version} cached write");
        assert!(!drawn(YmvOperation::Info));
        assert!(!drawn(YmvOperation::End));
        assert!(!drawn(YmvOperation::Frame(0)));
    }
}
