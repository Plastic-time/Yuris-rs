use super::*;
use crate::run::{layer::Layers, ymv::Global};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use yuris_core::vm::{YmvOperation, YmvTarget};

#[path = "../../../../../../yuris-host/tests/support/ymv.rs"]
mod support;

struct Fixture {
    root: PathBuf,
    bench: Bench,
    global: Global,
    layers: Layers,
    version: u32,
}

impl Fixture {
    fn uploaded(version: u32) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = loop {
            let path = std::env::temp_dir().join(format!(
                "yuris-ymv-texture-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create fixture directory: {error}"),
            }
        };
        fs::write(
            root.join("same.ymv"),
            support::movie(
                0,
                &[
                    (support::jpeg((9, 3), &[33, 97, 171]), Vec::new()),
                    (support::jpeg((9, 3), &[203, 51, 87]), Vec::new()),
                ],
            ),
        )
        .unwrap();
        fs::write(
            root.join("resized.ymv"),
            support::movie(0, &[(support::jpeg((7, 5), &[61, 113, 191]), Vec::new())]),
        )
        .unwrap();
        let mut bench = Bench::new(version);
        bench.graphics.texture_backend = true;
        bench.assets = Assets::new(&root).unwrap();
        bench
            .cg(&[("ID", "plane"), ("FILE", "")], &[("SX", 1), ("SY", 1)])
            .unwrap();
        let mut fixture = Self {
            root,
            bench,
            global: Global::default(),
            layers: Layers::default(),
            version,
        };
        fixture.ymv(YmvOperation::Load(b"same.ymv"));
        fixture.ymv(YmvOperation::Frame(0));
        if version == 500 {
            // 500 has no CG TEX allocation path. This fixture is conditional
            // on an existing texture; it does not enable a native 500 device.
            let layer = fixture.bench.layer("plane");
            layer.texture = layer.bitmap.as_ref().map(Texture::upload);
        } else {
            fixture.bench.cg(&[("ID", "plane")], &[("TEX", 1)]).unwrap();
        }
        fixture
            .bench
            .cg(
                &[("ID", "plane")],
                &[
                    ("FX", 400),
                    ("FY", 200),
                    ("FCX", 0),
                    ("FCY", 0),
                    ("MODE", 0),
                ],
            )
            .unwrap();
        fixture
    }

    fn ymv(&mut self, operation: YmvOperation<'_>) {
        self.global
            .command(
                self.version,
                Some(YmvTarget {
                    id: b"plane",
                    number: None,
                }),
                operation,
                (&mut self.bench.assets, false),
                Some(&mut self.bench.graphics),
                &mut self.layers,
            )
            .unwrap();
    }

    fn texture(&self) -> ((i64, i64), Vec<u8>) {
        pixels(
            self.bench
                .graphics
                .scene
                .get("plane", 0)
                .unwrap()
                .texture
                .as_ref()
                .unwrap()
                .bitmap(),
        )
    }

    fn cpu(&self) -> ((i64, i64), Vec<u8>) {
        pixels(
            self.bench
                .graphics
                .scene
                .get("plane", 0)
                .unwrap()
                .bitmap
                .as_ref()
                .unwrap(),
        )
    }

    fn assert_texture(&self, snapshot: &((i64, i64), Vec<u8>)) {
        let actual = self.texture();
        assert_eq!(actual.0, snapshot.0, "{} texture dimensions", self.version);
        assert!(
            actual.1 == snapshot.1,
            "{} uploaded texels changed",
            self.version
        );
    }

    fn hit(&self, point: (i64, i64)) -> Option<[u8; 4]> {
        // Play::hit reads this same CPU pixel path, not the uploaded texture.
        self.bench.graphics.scene.pixel_at("", "plane", 0, point)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn pixels(bitmap: &Bitmap) -> ((i64, i64), Vec<u8>) {
    let mut image = bitmap.clone();
    (bitmap.size(), image.pixels_mut().unwrap().as_raw().to_vec())
}

#[test]
fn ymv_texture_keeps_uploaded_pixels_and_size_while_cpu_and_dx_position_stay_live() {
    for version in [481, 500, 555] {
        let mut fixture = Fixture::uploaded(version);
        let uploaded = fixture.texture();
        assert_eq!(uploaded.0, (9, 3));
        assert_eq!(&uploaded.1[..4], &[33, 97, 171, 255]);
        let transform = fixture.bench.layer("plane").transform;

        fixture.ymv(YmvOperation::Frame(1));
        assert_eq!(fixture.cpu().0, (9, 3));
        assert_eq!(fixture.hit((6, 3)), Some([203, 51, 87, 255]));
        fixture.assert_texture(&uploaded);
        assert_eq!(fixture.bench.layer("plane").transform, transform);

        fixture.ymv(YmvOperation::Load(b"resized.ymv"));
        fixture.ymv(YmvOperation::Frame(0));
        assert_eq!(fixture.cpu().0, (7, 5));
        // New CPU row 4 exists even though the texture still has only 3 rows.
        assert_eq!(fixture.hit((10, 6)), Some([61, 113, 191, 255]));
        assert_eq!(fixture.hit((11, 6)), None);
        fixture.assert_texture(&uploaded);
        assert_eq!(fixture.bench.layer("plane").transform, transform);

        // Fix all other drawing state and remove masks. These interior probes
        // check a live translation, not an invariant screen hash or GPU edge.
        let before = fixture.bench.graphics.draw().unwrap();
        assert_ne!(
            before.get_pixel(6, 3).0[..3],
            [0; 3],
            "{version} before move"
        );
        assert_ne!(
            before.get_pixel(11, 3).0[..3],
            [0; 3],
            "{version} uploaded width survives CPU shrink"
        );
        assert_eq!(
            before.get_pixel(10, 6).0[..3],
            [0; 3],
            "{version} old texture height"
        );
        fixture
            .bench
            .cg(&[("ID", "plane")], &[("FX", 800), ("FY", 500)])
            .unwrap();
        assert_eq!(fixture.bench.layer("plane").transform.position, (800, 500));
        let after = fixture.bench.graphics.draw().unwrap();
        assert_eq!(
            after.get_pixel(6, 3).0[..3],
            [0; 3],
            "{version} old position"
        );
        assert_ne!(
            after.get_pixel(10, 6).0[..3],
            [0; 3],
            "{version} moved texture"
        );
        fixture.assert_texture(&uploaded);
        assert_eq!(fixture.hit((14, 9)), Some([61, 113, 191, 255]));
        assert!(fixture.bench.stubs().is_empty());
    }
}

#[test]
fn ymv_texture_same_size_texcopy_rebinds_cpu_without_resetting_live_transform() {
    for version in [481, 500, 555] {
        let mut fixture = Fixture::uploaded(version);
        let scale = if version == 500 {
            [("FSX", 12_500), ("FSY", 15_000)]
        } else {
            [("FBX", 12_500), ("FBY", 15_000)]
        };
        let mut numbers = vec![
            ("FX", 450),
            ("FY", 275),
            ("FRZ", 725),
            ("FCX", 350),
            ("FCY", -125),
        ];
        numbers.extend(scale);
        fixture.bench.cg(&[("ID", "plane")], &numbers).unwrap();
        let transform = fixture.bench.layer("plane").transform;
        let uploaded = fixture.texture();
        fixture.ymv(YmvOperation::Frame(1));
        fixture.assert_texture(&uploaded);
        let cpu = fixture.cpu();
        assert_eq!(cpu.0, (9, 3));
        assert_eq!(&cpu.1[..4], &[203, 51, 87, 255]);
        assert_eq!(fixture.bench.layer("plane").transform, transform);

        // Only equal CPU/texture dimensions are exercised here. Native mode1
        // does not establish that a differently sized GPU allocation is rebuilt.
        fixture
            .bench
            .run(
                b"CGACT",
                &[("ID", "plane"), ("ID2", "plane")],
                &[("TEXCOPY", 0)],
            )
            .unwrap();
        fixture.assert_texture(&cpu);
        assert!(fixture.cpu() == cpu, "{version} TEXCOPY changed CPU bitmap");
        // TEXCOPY round-trips the pivot through f32. These ordinary values
        // are exactly representable; very large pivot quantization is separate.
        assert_eq!(fixture.bench.layer("plane").transform, transform);
        assert!(fixture.bench.stubs().is_empty());
    }
}
