//! Opt-in regressions against locally installed game data.

use std::env;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sha2::{Digest, Sha256};
use yuris_core::ypf::Archive;

struct ErewhonBuild {
    archive: &'static str,
    listing: &'static str,
    extracted: &'static str,
    instructions: usize,
    words: usize,
}

const EREWHON_BUILDS: [ErewhonBuild; 5] = [
    ErewhonBuild {
        archive: "290cde9eea44900a23580f7aae5e7762dab81e786be2499eacd0b4636fa62a75",
        listing: "26bfd329817db9864c84f7c1ee8d16ef757773442f8566a3af61214fba0b47de",
        extracted: "d9435d81fe139920af0f67e23119a1aaff7bff622c18a4637aa470f2d045756e",
        instructions: 182_452,
        words: 39_629,
    },
    ErewhonBuild {
        archive: "1c85c3c1319c9a300d9a3fd3a6d090f6404ecf96fc4fb4c2162e363c8f4d422d",
        listing: "c948f6c1926c58876db5c230ca2a7a4f60fef3a79a8123a566f76a026fb8d8b7",
        extracted: "2cdb0c8704c504835a030a304bf1a8baf117671e448745a035af71bcfacc23e1",
        instructions: 183_590,
        words: 39_626,
    },
    ErewhonBuild {
        archive: "7ab04a144708ac1e952925c9da0e85d1e93b52e40b4bdfc681b977ffd9940546",
        listing: "6422afea278830fe7bf0fa7a83d460b1702b91393eb045caf42b22f8e86f61dd",
        extracted: "1e453a821dcd45dcc5196e0d1a138af30e0c33761d8a41b0f625590cb10d0ac5",
        instructions: 183_590,
        words: 39_626,
    },
    ErewhonBuild {
        archive: "c7fbfb01ef427178e51a2a5f607a0ab39c2138d046dc4ccf86848a32fd24ad6d",
        listing: "cf0f9de2f4eee96d4850cc574e31d5cc9fc92d7e9e60ed7df7f53ac52ca086dc",
        extracted: "839f2de74094d8cc757e56e53eb8ee3b471ad64b1681dd33e885bdfff4d16805",
        instructions: 183_656,
        words: 39_625,
    },
    ErewhonBuild {
        archive: "b9cfefe07f7775417230175b21248e82311c012eba8fca1927976831399da1ac",
        listing: "feafaf69ff3fdee331f73a810f3802e51930bfd869dfc0fffce540f0a7f71cd5",
        extracted: "d93b06aa3b5edaaf2dee0e387a3e9642d0b80d18c99119bc46ab9b182511f082",
        instructions: 183_656,
        words: 39_625,
    },
];
const OPENING_SHA256: &str = "06d63d06bf53c80124620a0baf9ceb604c070b5b293b161ec863c47b3fa715cb";

fn game_dir(sample_subdir: Option<&str>) -> Option<PathBuf> {
    let variable = if sample_subdir.is_some() {
        "YURIS_SAMPLES"
    } else {
        "YURIS_EREWHON"
    };
    let path = env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let Some(mut path) = path else {
        let message = format!(
            "skipped real-game regression: set {variable} to a local game data directory\n"
        );
        io::stderr().lock().write_all(message.as_bytes()).unwrap();
        return None;
    };
    if let Some(subdir) = sample_subdir {
        path.push(subdir);
    }
    Some(path)
}

fn run(path: &Path, args: &[&str], tail: &[&str]) -> Output {
    let result = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .args(args)
        .arg(path)
        .args(tail)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result
}

fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split_inclusive(|&byte| byte == b'\n')
        .map(|line| line.strip_suffix(b"\n").unwrap_or(line))
}

#[test]
fn erewhon_archive_disassembly_and_opening() {
    let Some(game) = game_dir(None) else {
        return;
    };
    let bundle = game.join("pac").join("bn.ypf");
    let hash = format!("{:x}", Sha256::digest(fs::read(&bundle).unwrap()));
    let build = EREWHON_BUILDS
        .iter()
        .find(|build| hash == build.archive)
        .unwrap_or_else(|| panic!("unrecognized Erewhon bn.ypf SHA-256 {hash}"));

    let listing = run(&bundle, &["ypf", "list"], &[]);
    let mut archive = Archive::open(File::open(&bundle).unwrap()).unwrap();
    assert_eq!(archive.version(), 481);
    assert_eq!(lines(&listing.stdout).count(), 425);
    assert_eq!(
        format!("{:x}", Sha256::digest(&listing.stdout)),
        build.listing
    );
    assert_eq!(archive.entries().len(), 425);
    let mut digest = Sha256::new();
    let mut data = Vec::new();
    for index in 0..archive.entries().len() {
        data.clear();
        archive.write_entry(index, &mut data).unwrap();
        digest.update(Sha256::digest(&data));
    }
    assert_eq!(format!("{:x}", digest.finalize()), build.extracted);

    let disassembly = run(&bundle, &["ybn", "disasm"], &[]);
    assert_eq!(lines(&disassembly.stdout).count(), build.instructions);
    assert_eq!(
        lines(&disassembly.stdout)
            .filter(|line| line.split(|&byte| byte == b'\t').nth(3) == Some(b"WORD"))
            .count(),
        build.words
    );

    let opening = run(&game, &["run"], &["--max-lines", "20"]);
    assert_eq!(lines(&opening.stdout).count(), 20);
    assert_eq!(
        format!("{:x}", Sha256::digest(&opening.stdout)),
        OPENING_SHA256
    );
}
