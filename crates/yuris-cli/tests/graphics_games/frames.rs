use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use sha2::{Digest, Sha256};
use yuris_host::decode;

use super::super::{SAMPLES, find_game, game_dir, run};

const MS_GOTHIC: &str = "font resolved \"ＭＳ ゴシック\" -> \"ＭＳ ゴシック\" (installed)";
const EROGE_GDI: &str = "font resolved \"HG丸ｺﾞｼｯｸM-PRO\" -> \"MS PGothic\" (GDI)";

struct FrameExpectations {
    size: (u32, u32),
    hashes: [&'static str; 2],
    choices: &'static [&'static str],
    face: &'static str,
    first_line_preview: bool,
}

const EXPECTED: [FrameExpectations; 8] = [
    FrameExpectations {
        size: (800, 600),
        hashes: [
            "6ea33c30319afe4105c068afba3ec15b3a449b4df2ce42ff9ba7afdd8abb5ad7",
            "4fca5b21d22c7377768199151115eaf4743d53ecda77a6a3e1275ce329c09318",
        ],
        choices: &["--choices", "1,1"],
        face: MS_GOTHIC,
        first_line_preview: false,
    },
    FrameExpectations {
        size: (800, 600),
        hashes: [
            "8850ad7775d9cdc91db53a286e2e7db26bf0b07e2841fa1ed3d9c33464e71072",
            "ffceaddec9d2d93c49152c7bc594cea7da9a82250dd8e7320bb9c262f0d2f430",
        ],
        choices: &[],
        face: EROGE_GDI,
        first_line_preview: false,
    },
    FrameExpectations {
        size: (800, 600),
        hashes: [
            "0e6482856132f7bd10c31d5f2176dedee77233202ded75adcbaf6e41032fcc78",
            "7036fed915041e1d90888b36fd03c1b1eb29df6e085012f1befdb647138d5321",
        ],
        choices: &[],
        face: MS_GOTHIC,
        first_line_preview: false,
    },
    FrameExpectations {
        size: (1152, 720),
        hashes: [
            "a9f48dfea41b40d2f46760e317b359656fa4f3ed7e51fb1191f1ed080667df0e",
            "84c24ec1d22cb1ad1562d5e1025f94b2ec703a3ebe2e91e5d4d719c7fe2dd1b0",
        ],
        choices: &[],
        face: MS_GOTHIC,
        first_line_preview: true,
    },
    FrameExpectations {
        size: (1728, 1080),
        hashes: [
            "f1a05cc8684d419f802e8172d2c398b67db05fca5528ab39d4e72754afadf8fa",
            "24ebf380a5e26ce61f01fce7057dcb8a59cfbb547e6f31f25a92b1be3833fe15",
        ],
        choices: &[],
        face: MS_GOTHIC,
        first_line_preview: false,
    },
    FrameExpectations {
        size: (1280, 720),
        hashes: [
            "c5cf909a1e15439f39f524cc950f49265b85897c0e3427b54cbfc952f240cd43",
            "c4c4aa2f32d6637489605d7019d372d28a021380294396cf5109452ac714a7b2",
        ],
        choices: &[],
        face: MS_GOTHIC,
        first_line_preview: false,
    },
    FrameExpectations {
        size: (1920, 1080),
        hashes: [
            "859e6209b751eaeeacb6f6a8789a0afab49e535bf0094bac25bede53aaf51a0a",
            "8696035bad5dc5d25db54ccd569e56fb971db4cd5eb91212e9dd9a72ab39d1ff",
        ],
        choices: &[],
        face: MS_GOTHIC,
        first_line_preview: false,
    },
    FrameExpectations {
        size: (1152, 720),
        hashes: [
            "7c7154a0bbf6d654952a9edc437481adbc24868d6c65049d9320737aa530f62d",
            "6fd7d8e999d193d5dd8e95ed71b29cf6a2a01557591d38c8c2a58b365dc7913f",
        ],
        choices: &[],
        face: MS_GOTHIC,
        first_line_preview: false,
    },
];

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let index = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("yuris-frames-{}-{index}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for name in ["title.png", "line-1.png", "override.png"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn verify_frames(game: &Path, expected: &FrameExpectations) {
    let scratch = Scratch::new().unwrap();
    for ((target, name), hash) in [("title", "title.png"), ("line:1", "line-1.png")]
        .into_iter()
        .zip(expected.hashes)
    {
        let png = scratch.0.join(name);
        let mut args = vec!["--at", target, "--out", png.to_str().unwrap()];
        args.extend_from_slice(expected.choices);
        let result = run(game, &["render"], &args);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(
            stderr
                .lines()
                .any(|line| line.starts_with("dialogue preview")),
            target == "line:1" && expected.first_line_preview,
            "{} {target}",
            game.display()
        );
        let faces: Vec<_> = stderr
            .lines()
            .filter(|line| line.starts_with("font resolved "))
            .collect();
        assert_eq!(faces, [expected.face], "{} {target}", game.display());
        let pixels = decode(&fs::read(png).unwrap()).unwrap();
        assert_eq!(pixels.dimensions(), expected.size);
        let first = pixels.get_pixel(0, 0);
        assert!(
            pixels.pixels().any(|p| p != first),
            "{} {target} is a blank frame",
            game.display()
        );
        assert_eq!(
            format!("{:x}", Sha256::digest(pixels.as_raw())),
            hash,
            "{} {target}",
            game.display()
        );
    }
}

#[test]
fn sample_frames_match_their_rgba_hashes_and_resolved_fonts() {
    let Some(root) = game_dir(Some("")) else {
        return;
    };
    for (sample, expected) in SAMPLES.iter().zip(&EXPECTED) {
        verify_frames(
            &find_game(&root.join(sample.directory), sample.name),
            expected,
        );
    }
}

#[test]
fn erewhon_title_and_first_line_match_their_rgba_hashes() {
    let Some(root) = game_dir(None) else {
        return;
    };
    let expected = FrameExpectations {
        size: (1152, 720),
        hashes: [
            "6975b950e8523975ef721ee6a9725f82f3a25ea8cd4b33ffb91d94047ceb3eb0",
            "01e8346a5eeeda8a7ed8d048ef8654f12133eefcb4afdd4f8472495fc2206b1d",
        ],
        choices: &[],
        face: MS_GOTHIC,
        first_line_preview: true,
    };
    verify_frames(&find_game(&root, "bn.ypf"), &expected);
}

#[test]
fn eroge_accepts_an_explicit_font_override() {
    let sample = &SAMPLES[1];
    let Some(root) = game_dir(Some(sample.directory)) else {
        return;
    };
    let scratch = Scratch::new().unwrap();
    let png = scratch.0.join("override.png");
    let output = run(
        &find_game(&root, sample.name),
        &["render"],
        &[
            "--at",
            "title",
            "--out",
            png.to_str().unwrap(),
            "--font-substitute",
            "HG丸ｺﾞｼｯｸM-PRO=MS Gothic",
        ],
    );
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .lines()
            .any(|line| line == "font resolved \"HG丸ｺﾞｼｯｸM-PRO\" -> \"MS Gothic\" (override)")
    );
    assert_eq!(
        decode(&fs::read(png).unwrap()).unwrap().dimensions(),
        (800, 600)
    );
}
