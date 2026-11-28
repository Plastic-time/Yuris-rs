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
    },
    FrameExpectations {
        size: (800, 600),
        hashes: [
            "8850ad7775d9cdc91db53a286e2e7db26bf0b07e2841fa1ed3d9c33464e71072",
            "ffceaddec9d2d93c49152c7bc594cea7da9a82250dd8e7320bb9c262f0d2f430",
        ],
        choices: &[],
        face: EROGE_GDI,
    },
    FrameExpectations {
        size: (800, 600),
        hashes: [
            "0e6482856132f7bd10c31d5f2176dedee77233202ded75adcbaf6e41032fcc78",
            "b455a9d5567e1b23f26be934a615275c0d51a5e89f10488d3acbb4f49149d685",
        ],
        choices: &[],
        face: MS_GOTHIC,
    },
    FrameExpectations {
        size: (1152, 720),
        hashes: [
            "a9f48dfea41b40d2f46760e317b359656fa4f3ed7e51fb1191f1ed080667df0e",
            "123e42ceeb2a7b9fc68d2fc9f9eb0880015fe48f8ffb6179463098a0443b5ebb",
        ],
        choices: &[],
        face: MS_GOTHIC,
    },
    FrameExpectations {
        size: (1728, 1080),
        hashes: [
            "f1a05cc8684d419f802e8172d2c398b67db05fca5528ab39d4e72754afadf8fa",
            "6efe392ff785ae12534a7ee3da8a3c06b5c246b3381fbb86898d5bfbf6f7562b",
        ],
        choices: &[],
        face: MS_GOTHIC,
    },
    FrameExpectations {
        size: (1280, 720),
        hashes: [
            "c5cf909a1e15439f39f524cc950f49265b85897c0e3427b54cbfc952f240cd43",
            "0809b6da74fc5247e45b3632e9900be352e83356496ba5fc3a51f77ebfae3e29",
        ],
        choices: &[],
        face: MS_GOTHIC,
    },
    FrameExpectations {
        size: (1920, 1080),
        hashes: [
            "859e6209b751eaeeacb6f6a8789a0afab49e535bf0094bac25bede53aaf51a0a",
            "7a49bb34456f2003684d809ab6841b973d2808ecef758b0b8a8a7d8a0984b75a",
        ],
        choices: &[],
        face: MS_GOTHIC,
    },
    FrameExpectations {
        size: (1152, 720),
        hashes: [
            "7c7154a0bbf6d654952a9edc437481adbc24868d6c65049d9320737aa530f62d",
            "2d6d6c2f558664c6a3e65d38e6a6d5e56e81b085c27fd1a9ce0a9effa54836e7",
        ],
        choices: &[],
        face: MS_GOTHIC,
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
        for name in [
            "title.png",
            "line-1.png",
            "line-30.png",
            "override.png",
            "transition.png",
        ] {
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
        verify_frame(game, expected, target, hash, &scratch.0.join(name));
    }
}

fn verify_frame(game: &Path, expected: &FrameExpectations, target: &str, hash: &str, png: &Path) {
    let mut args = vec!["--at", target, "--out", png.to_str().unwrap()];
    args.extend_from_slice(expected.choices);
    let result = run(game, &["render"], &args);
    let stderr = String::from_utf8(result.stderr).unwrap();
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
fn sacrifice_street_scene_matches_its_rgba_hash() {
    let Some(root) = game_dir(Some("")) else {
        return;
    };
    let index = 7;
    let sample = &SAMPLES[index];
    let game = find_game(&root.join(sample.directory), sample.name);
    let scratch = Scratch::new().unwrap();
    verify_frame(
        &game,
        &EXPECTED[index],
        "line:30",
        "6d9628c53f475be5fd9278e9d38dac23bee573a91cd5c6d5a0eae60c52c81b37",
        &scratch.0.join("line-30.png"),
    );
}

#[test]
fn scripted_fades_match_numbered_rgba_frames() {
    let Some(root) = game_dir(Some("")) else {
        return;
    };
    // Four-leaf's intro ramps up through A=64/128/192. The Drapri
    // title fade steps down through A=250/136/16 after New Game.
    let samples = [
        (
            0,
            [
                (
                    3,
                    500,
                    "aec0115545ad551dab09ea57eecec64edbe0e980ff1afe17ac3d672a24c29c18",
                ),
                (
                    4,
                    750,
                    "6b5eccc368c181331f913f1334221b59baff470a387789465446863bbbce8e03",
                ),
                (
                    5,
                    1000,
                    "bab8194b316fa5b9617be5141e049364fd91cd5cac5e97a37255ed330c059cbc",
                ),
            ],
        ),
        (
            6,
            [
                (
                    61,
                    15000,
                    "13093d98393961be25c8bfd042367b2f6f7f614c8ea152b5df7ad93f9b159672",
                ),
                (
                    80,
                    19750,
                    "dcdeccfbabb17cfc8efd62b07c4ea426b0956061ab76b619fa024954d8edb007",
                ),
                (
                    100,
                    24750,
                    "cace67dfecf2067fc43140812cb9a68ff7dddb42918a03da031e514d16485d0f",
                ),
            ],
        ),
    ];
    let scratch = Scratch::new().unwrap();
    let png = scratch.0.join("transition.png");
    for (index, frames) in samples {
        let sample = &SAMPLES[index];
        let game = find_game(&root.join(sample.directory), sample.name);
        let expected = &EXPECTED[index];
        for (number, clock_ms, hash) in frames {
            let target = format!("frame:{number}");
            let mut args = vec!["--at", &target, "--out", png.to_str().unwrap()];
            args.extend_from_slice(expected.choices);
            let result = run(&game, &["render"], &args);
            let stderr = String::from_utf8(result.stderr).unwrap();
            assert!(stderr.contains(&format!("frame {number} at {clock_ms} virtual ms")));
            assert!(stderr.lines().any(|line| line == expected.face));
            let pixels = decode(&fs::read(&png).unwrap()).unwrap();
            assert_eq!(pixels.dimensions(), expected.size);
            let first = pixels.get_pixel(0, 0);
            assert!(pixels.pixels().any(|pixel| pixel != first));
            assert_eq!(
                format!("{:x}", Sha256::digest(pixels.as_raw())),
                hash,
                "{} {target}",
                sample.directory
            );
        }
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
            "0da0fcbdb2c46b19fd3e1b27f001b5ae669de4e384fcbf5f039259732868ac63",
        ],
        choices: &[],
        face: MS_GOTHIC,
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
