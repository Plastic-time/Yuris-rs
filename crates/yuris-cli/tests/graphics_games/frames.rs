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
            "5d58010fbfc0d624daa2aec33db653c259f9e66e61130d639c5e73ee78df768c",
            "4082fae5c28069ed365f21de1eec400ebfaf743fcdc11cfabe0c01642376fd0c",
        ],
        choices: &["--choices", "1,1"],
        faces: [&[MS_GOTHIC], &[MS_GOTHIC]],
    },
    FrameExpectations {
        size: (800, 600),
        hashes: [
            "eeae7b878afb4ba4697dfec9c3dc3fc2aa8913ac55b4f8da05a8488ab86ddfb6",
            "ff918aaa7bdba8b2d8ebb0978f393c6df62fae3423b73280f919b35ec801d7f9",
        ],
        choices: &[],
        faces: [&[EROGE_GDI], &[EROGE_GDI]],
    },
    FrameExpectations {
        size: (800, 600),
        hashes: [
            "25f9a62b2d594785eb2ad66a43be0029273d9eeb3dd09162f62baa1d5e422e46",
            "6205e67c6a686e6868efe8964bd48516f3e20ed95735951d997d954fd9c5d18a",
        ],
        choices: &[],
        faces: [&[], &[MS_GOTHIC]],
    },
    FrameExpectations {
        size: (1152, 720),
        hashes: [
            "6b6d3fb9343eda4616a63f007fe817707a9c8906cd311659cbd84b8f8adaddb6",
            "d6288cab9a19c7b619984d0d2f36e28fe079717ae0bc39cb7255ceccc5f8c660",
        ],
        choices: &[],
        faces: [&[], &[DEFAULT, MS_GOTHIC]],
    },
    FrameExpectations {
        size: (1728, 1080),
        hashes: [
            "713a6f7ee7d6ff128f5b00d2737ce6cfbbc5fc7ccf01b08d88f4a7e0f34941af",
            "6ea7724f818b8452ecce382f7ec43d99b8d5070a919987fe020d8a0fcc7e4b6f",
        ],
        choices: &[],
        faces: [&[], &[DEFAULT, MS_GOTHIC]],
    },
    FrameExpectations {
        size: (1280, 720),
        hashes: [
            "feb99194f38c8c462337288cebc464fa8d5eb0c9ae46244e0acd714e865bf0dd",
            "d4a7a15d5e4caa49d4793ddf0c5730d2ceac00a503cc3b9f2b88b8a66aa24e84",
        ],
        choices: &[],
        faces: [&[], &[MS_GOTHIC]],
    },
    FrameExpectations {
        size: (1920, 1080),
        hashes: [
            "748197c88c24962d54a9a20ab951adb38c666f7f258039347816272c7d740e88",
            "ca08caf6b6b1f4e3180b3f727f0fcc67530d0eb4502c2d7196ebf0920176709f",
        ],
        choices: &[],
        faces: [&[], &[MS_GOTHIC]],
    },
    FrameExpectations {
        size: (1152, 720),
        hashes: [
            "3677a301636a6567e9da9dcc1c498be84fce3bad8bdf9cf2f48ee42985c888d4",
            "d48f9439ce5d50dc896134ebe4aa713074a1fb87c0e7c6d746e00cac613e7aa5",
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
        "827731447cb19f67fa772854280bad83f28189529c7caf8b1b1b285c6d5ba743",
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
                    "d5644b8f0c55797fde2719e8fa0c944f10b4b185a53e03cc470cb35ee1d43abc",
                ),
                (
                    4,
                    750,
                    "23c38624912e7be4d83c4446b16eff467921ba717885778120ceaacbd8d6b325",
                ),
                (
                    5,
                    1000,
                    "b9549b48764a4f8df3878e0bd5bf050a02a2440709e38423b0b7339f97bf58df",
                ),
            ],
        ),
        (
            6,
            [
                (
                    61,
                    15000,
                    "214270a680b1895b94bf6e2daa629fea6766b05d5c0850440acc9046d6f42c80",
                ),
                (
                    80,
                    19750,
                    "5c9498e3a261bc46e63c8fd18a2fbca71bf9270b7aa81f4d60614585dfebccca",
                ),
                (
                    100,
                    24750,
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
            "85995896678ff8279f4574ec36ae61922e10e386c18bc45008d896f5e024daa1",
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
