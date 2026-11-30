use super::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use yuris_core::vm::{Site, VisualCommand, VisualOperand, VisualResult};
use yuris_host::Bitmap;

#[path = "../../../../yuris-host/tests/support/ymv.rs"]
mod support;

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
