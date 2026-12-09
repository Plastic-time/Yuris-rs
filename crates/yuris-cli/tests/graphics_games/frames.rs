use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use sha2::{Digest, Sha256};
use yuris_host::decode;

use super::super::{SAMPLES, find_game, game_dir, run};

const MS_GOTHIC: &str = "font resolved \"ＭＳ ゴシック\" -> \"ＭＳ ゴシック\" (installed)";
const DEFAULT: &str = "font resolved \"MS Gothic\" -> \"MS Gothic\" (installed)";
const EROGE_GDI: &str = "font resolved \"HG丸ｺﾞｼｯｸM-PRO\" -> \"MS PGothic\" (GDI)";

struct FrameExpectations {
    size: (u32, u32),
    hashes: [&'static str; 2],
    choices: &'static [&'static str],
    faces: [&'static [&'static str]; 2],
}

const EXPECTED: [FrameExpectations; 8] = [
    FrameExpectations {
        size: (800, 600),
        hashes: [
            "8d1963bb2de05106ccb953406714db3f75c652b6f8e3d4271a082fccbd0234b0",
            "9e440bb5ea1370669347e363f263ac84f9530e809d90b312be902c95d2077e89",
        ],
        choices: &["--choices", "1,1"],
        faces: [&[MS_GOTHIC], &[MS_GOTHIC]],
    },
    FrameExpectations {
        size: (800, 600),
        hashes: [
            "3bf251e1513cb4b5dfb92cdf7b731c9ed12e9005e83457cdeb790d6fe4b3e057",
            "68186d5e0c94c5966bb58e1c75b43e48ec95a21832bfacb7a34961c2558530fa",
        ],
        choices: &[],
        faces: [&[EROGE_GDI], &[EROGE_GDI]],
    },
    FrameExpectations {
        size: (800, 600),
        hashes: [
            "571aa766467965821c994c225c51fdc4464a445e5b12fd0a463b2deedb006b93",
            "6205e67c6a686e6868efe8964bd48516f3e20ed95735951d997d954fd9c5d18a",
        ],
        choices: &[],
        faces: [&[], &[MS_GOTHIC]],
    },
    FrameExpectations {
        size: (1152, 720),
        hashes: [
            "6091139e19f9113418599a6beaf60266407f2528d576f8e85cdd5316f0a09385",
            "475ed8b5f5420ce50cb07de47bfbba9eb7e25c2078a7ec544cd525a05df9632d",
        ],
        choices: &[],
        faces: [&[], &[DEFAULT, MS_GOTHIC]],
    },
    FrameExpectations {
        size: (1728, 1080),
        hashes: [
            "713a6f7ee7d6ff128f5b00d2737ce6cfbbc5fc7ccf01b08d88f4a7e0f34941af",
            "be60670ce753d4ef35f03c7444aaa1e8ed6e673079c2c4798efcb8e6d4541ae0",
        ],
        choices: &[],
        faces: [&[], &[DEFAULT, MS_GOTHIC]],
    },
    FrameExpectations {
        size: (1280, 720),
        hashes: [
            "feb99194f38c8c462337288cebc464fa8d5eb0c9ae46244e0acd714e865bf0dd",
            "30c57d176ea8e3df93905c121008c0d0c6140abc228cfd34340756e100df9702",
        ],
        choices: &[],
        faces: [&[], &[MS_GOTHIC]],
    },
    FrameExpectations {
        size: (1920, 1080),
        hashes: [
            "748197c88c24962d54a9a20ab951adb38c666f7f258039347816272c7d740e88",
            "2c46b9a9747d0eb124dc694715caadb4d44da459399d7e43367eeabb2a6281bb",
        ],
        choices: &[],
        faces: [&[], &[MS_GOTHIC]],
    },
    FrameExpectations {
        size: (1152, 720),
        hashes: [
            "2b1fa3fcb1816a68f02a4cf9d7a69580cfddd7e272a4a634acacf1d6f286d17e",
            "bc73c1971e39c52816975cbe3159d4bb733fa371b9002bd4b8420c05f666f4ac",
        ],
        choices: &[],
        faces: [&[], &[MS_GOTHIC]],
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
    for (index, ((target, name), hash)) in [("title", "title.png"), ("line:1", "line-1.png")]
        .into_iter()
        .zip(expected.hashes)
        .enumerate()
    {
        verify_frame(
            game,
            expected,
            target,
            hash,
            expected.faces[index],
            &scratch.0.join(name),
        );
    }
}

fn verify_frame(
    game: &Path,
    expected: &FrameExpectations,
    target: &str,
    hash: &str,
    expected_faces: &[&str],
    png: &Path,
) {
    let mut args = vec!["--at", target, "--out", png.to_str().unwrap()];
    args.extend_from_slice(expected.choices);
    let result = run(game, &["render"], &args);
    let stderr = String::from_utf8(result.stderr).unwrap();
    let faces: Vec<_> = stderr
        .lines()
        .filter(|line| line.starts_with("font resolved "))
        .collect();
    assert_eq!(faces, expected_faces, "{} {target}", game.display());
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
        // TEXTLINE keeps unread text white; COLOR removes gray placeholders.
        // SYSTEM starts at Z=100. This virtual click-wait snapshot has the
        // voice controls hidden and a different wait-indicator appearance.
        "d5d84b35f0939694f54de4826d82ae3ee54f26e658924c7f9afa1f71d0650266",
        EXPECTED[index].faces[1],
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
                    "a3f393b740924ba8cf44a2616d5d851f16e0f7e3c7889a3e6c2f1dfa8582bace",
                ),
                (
                    4,
                    750,
                    "5c3783e09fcaa45c21eee3033b8db3dea47315efa1b7c615f8b1de55ac1854ae",
                ),
                (
                    5,
                    1000,
                    "fbe6d2f842342d3b4f47d68e612e3d6fee471ca7ed7fc0f62b8ca99c509acad0",
                ),
            ],
        ),
        // SOUNDINFO now preserves Drapri's 500 ms BGM wait before the title fade.
        (
            6,
            [
                (
                    63,
                    15500,
                    "214270a680b1895b94bf6e2daa629fea6766b05d5c0850440acc9046d6f42c80",
                ),
                (
                    82,
                    20250,
                    "5c9498e3a261bc46e63c8fd18a2fbca71bf9270b7aa81f4d60614585dfebccca",
                ),
                (
                    102,
                    25250,
                    "6501bff1cc45aaeee358eebea06a6b1c83fba93373c6d5b0679fdd508bdff02f",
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
            let faces: Vec<_> = stderr
                .lines()
                .filter(|line| line.starts_with("font resolved "))
                .collect();
            assert_eq!(faces, expected.faces[0]);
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
            "acd9ab87f304290402ac7820687bfb2e904e29572241e6f577c8401bd3dc7357",
            "b65b2e88efa38c8e3b243e18cd547aa761997938ed5b7a148461562e7962a893",
        ],
        choices: &[],
        faces: [&[], &[DEFAULT, MS_GOTHIC]],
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
