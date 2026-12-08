//! Opt-in regressions against locally installed game data.

use std::env;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sha2::{Digest, Sha256};
use yuris_core::ypf::Archive;

#[path = "graphics_games/mod.rs"]
mod graphics_games;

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

struct Sample {
    directory: &'static str,
    name: &'static str,
    version: u32,
    count: usize,
    listing: &'static str,
    extracted: &'static str,
    instructions: usize,
    words: usize,
}

const SAMPLES: [Sample; 8] = [
    Sample {
        directory: "four-leaf/game-files/SETUP",
        name: "ysbin.ypf",
        version: 247,
        count: 105,
        listing: "cd0717c18a08e079d8598ca08fab015923b76a4820adef0a9cea21fea487d8f9",
        extracted: "f607b58888f90c32144812c2d82fe55fb27c3a6ae90ed92d3a785a6b3b6d1741",
        instructions: 21_474,
        words: 1_802,
    },
    Sample {
        directory: "eroge/unpacked",
        name: "bn.ypf",
        version: 290,
        count: 322,
        listing: "d702ec649a167df890ac061ecf8e7730874640071898faf917cd83b3c7e5cb56",
        extracted: "11e428adbfdc91c7b4e89a791d97c767169ac5d20bb74b72ce128be84dd54320",
        instructions: 143_065,
        words: 27_331,
    },
    Sample {
        directory: "euphoria-disc/game-disc-1/data",
        name: "bn.ypf",
        version: 500,
        count: 585,
        listing: "97eb35c8865563278594507f356729818e82436e30b46e037fe172a3259fb478",
        extracted: "e5847a1de177ec3075eb5e8a06bb01a7adff395f071c03cc15a7c653b24f7ab4",
        instructions: 166_333,
        words: 37_761,
    },
    Sample {
        directory: "maggot-disc/disc-1/data",
        name: "bn.ypf",
        version: 490,
        count: 341,
        listing: "4b52779cee5c69c04b2f6ac548af40e18d3c7681b26f4428d4c7bfe8d3552db4",
        extracted: "bd0df55950b2eb9ef8bdd776d7361d24ce1d1feecfc31d13b0342210d987ec32",
        instructions: 132_987,
        words: 18_988,
    },
    Sample {
        directory: "fraternite-hd/game-files/FRATERNITE HD",
        name: "bn.ypf",
        version: 490,
        count: 322,
        listing: "1c4aa38ef472b78290f99bb6c320fe7707009cc2dedb0020c4a92383106da0f6",
        extracted: "ae246a02990f8f421da1cd93aa1b4d163ad73a04e8a5ac5f84bec40393731b5d",
        instructions: 128_877,
        words: 23_214,
    },
    Sample {
        directory: "neko-nin/disc-1/data",
        name: "bn.ypf",
        version: 500,
        count: 356,
        listing: "a7112513d4cddf35baf5c95bd211df72bba0a99f13e0cd3ff7588dd4157f8d96",
        extracted: "d26dbdc56e71c9256d1ff7a5a932bb058e9e9dc412891943661532a2a9c25a23",
        instructions: 102_342,
        words: 0,
    },
    Sample {
        directory: "drapri/unpacked",
        name: "bn.ypf",
        version: 500,
        count: 299,
        listing: "0ab0cd7eff93fd0a34913958ecada1ccafcd9febeddfa82785504bb0408fe583",
        extracted: "ddf899d2c881ea14ad713a2261f2db8c88aff5f619aed6969f6baca0ca18bebf",
        instructions: 81_105,
        words: 0,
    },
    Sample {
        directory: "sacrifice-villains/disc-1/data",
        name: "bn.ypf",
        version: 500,
        count: 280,
        listing: "63250eaf1992e671de4375d2a47f0c6205e9f66cbec80ef2a7de498067a4acbe",
        extracted: "00f5d8b3d91de913ae1fc2968a7515f786a654a2af613f8c9bdd9a4c206c39a4",
        instructions: 117_797,
        words: 19_512,
    },
];

const OPENINGS: [(usize, usize, &str); SAMPLES.len()] = [
    (
        0,
        2,
        "45ac286e71737b7521129c75d6e8adc9e267468be35e05d2875cc4bed1344238",
    ),
    (
        1,
        1,
        "376c11b27f8a710c4c440b403bf02b70339d7c6fc1db9acda1d952c28c4b347d",
    ),
    (
        2,
        2,
        "3fa8c3e2dc13c10aa8909623ba4d3c39ff3c53235e32708b4f351499900adcf8",
    ),
    (
        3,
        1,
        "e74c2ba553a9e80196ce6f921b792034d2a3b504998337c6b5f2a9c82461560a",
    ),
    (
        4,
        1,
        "a1b902529fbcdb4120d35a133f2c53a8f7ae519233367c2886621f85934c7abb",
    ),
    (
        5,
        1,
        "37752a318db3ce6e276a942e4f8174c71f9de1b67dfbfc93d8f7d18fb5a51512",
    ),
    (
        6,
        1,
        "cd4d643c9ba2c0dd2d29ab103d32f86ac83201874aeb684ec4768471aeee8f8a",
    ),
    (
        7,
        1,
        "d9007ced4069f7e9452f65b10f50bdbdce9b9dbfeb9717b992f84f5638258e5c",
    ),
];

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
    // 555 frames depend on the drawing workers, which follow the processor
    // count. Four keeps the expected hashes the same on every machine.
    let result = Command::new(env!("CARGO_BIN_EXE_yuris"))
        .args(args)
        .arg(path)
        .args(tail)
        .env("YURIS_PROCESSORS", "4")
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

fn find_game(directory: &Path, bundle: &str) -> PathBuf {
    if directory.join("pac").join(bundle).is_file() {
        return directory.to_owned();
    }
    let mut games = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| {
            graphics_games::image_data_directory(&entry.file_name())
                && entry.file_type().unwrap().is_dir()
        })
        .map(|entry| entry.path())
        .filter(|path| path.join("pac").join(bundle).is_file());
    let game = games
        .next()
        .unwrap_or_else(|| panic!("missing {bundle} below {}", directory.display()));
    assert!(games.next().is_none(), "multiple matches for {bundle}");
    game
}

#[test]
fn sample_archives_and_disassembly() {
    let Some(root) = game_dir(Some("")) else {
        return;
    };
    for sample in &SAMPLES {
        let game = find_game(&root.join(sample.directory), sample.name);
        verify_bundle(&game.join("pac").join(sample.name), sample);
    }
}

#[test]
fn sample_openings_follow_the_first_choices() {
    let Some(root) = game_dir(Some("")) else {
        return;
    };
    for (index, choices, expected) in OPENINGS {
        let sample = &SAMPLES[index];
        let game = find_game(&root.join(sample.directory), sample.name);
        verify_opening(&game, "1,1", 200, 200, choices, expected);
    }

    let sample = &SAMPLES[2];
    let game = find_game(&root.join(sample.directory), sample.name);
    verify_opening(
        &game,
        "1,2",
        200,
        92,
        3,
        "293885e09ac772fbf56cf352144ed7677307d8b4a4dc27f5befeffd4f04f4986",
    );
}

#[test]
fn four_leaf_and_eroge_menu_scripts_run_in_the_vm() {
    let Some(root) = game_dir(Some("")) else {
        return;
    };
    // Both games define their menu tree before the first line. Their F1-F10
    // shortcuts read these definitions through MENUINFO.
    for sample in &SAMPLES[..2] {
        let game = find_game(&root.join(sample.directory), sample.name);
        let output = run(&game, &["run"], &["--scan", "--max-lines", "1"]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("stopped: line limit"), "{stderr}");
        for command in ["MENU:", "MENUINFO:", "MENUEND:", "MENUACT:"] {
            assert!(!stderr.contains(command), "{stderr}");
        }
    }
}

#[test]
fn sample_replays_continue_past_the_stage_b_stops() {
    let Some(root) = game_dir(Some("")) else {
        return;
    };
    let replay = ["1"; 40].join(",");
    for (index, choices, digest) in [
        (
            0,
            6,
            "96338425b52e61568ed04ed3ef6f6fc3d3e85ada745e2a5be80835baccc9d684",
        ),
        (
            1,
            8,
            "6e3e49e91f71692026be57ecf3b12dd0f961d241c1e2a24a6f41705f07425ddb",
        ),
        (
            2,
            6,
            "c26f865d316ef1e4865fd57574b1c5e8f25f4609d53c5230ab95e26415e936fd",
        ),
        (
            7,
            1,
            "b0126a79f9f0d58d3a6e180e978bc6824e11fc6c508d311ea0cd5e3c7fcabe95",
        ),
    ] {
        let sample = &SAMPLES[index];
        let game = find_game(&root.join(sample.directory), sample.name);
        verify_opening(&game, &replay, 3_000, 3_000, choices, digest);
    }
}

fn verify_opening(
    game: &Path,
    replay: &str,
    max_lines: usize,
    records: usize,
    choices: usize,
    expected: &str,
) {
    let opening = run(
        game,
        &["run"],
        &["--choices", replay, "--max-lines", &max_lines.to_string()],
    );
    assert_eq!(
        lines(&opening.stdout).count(),
        records,
        "{}",
        game.display()
    );
    assert_eq!(
        lines(&opening.stderr)
            .filter(|line| line.starts_with(b"choice "))
            .count(),
        choices,
        "{}",
        game.display()
    );
    if records == max_lines {
        assert!(
            lines(&opening.stderr).any(|line| line == b"stopped: line limit"),
            "{}",
            game.display()
        );
    }
    assert_eq!(
        format!("{:x}", Sha256::digest(&opening.stdout)),
        expected,
        "{}",
        game.display()
    );
}

fn verify_bundle(bundle: &Path, sample: &Sample) {
    let listing = run(bundle, &["ypf", "list"], &[]);
    let mut archive = Archive::open(File::open(bundle).unwrap()).unwrap();
    assert_eq!(archive.version(), sample.version);
    assert_eq!(lines(&listing.stdout).count(), sample.count);
    assert_eq!(
        format!("{:x}", Sha256::digest(&listing.stdout)),
        sample.listing
    );
    assert_eq!(archive.entries().len(), sample.count);
    let mut digest = Sha256::new();
    let mut data = Vec::new();
    for index in 0..archive.entries().len() {
        data.clear();
        archive.write_entry(index, &mut data).unwrap();
        digest.update(Sha256::digest(&data));
    }
    assert_eq!(format!("{:x}", digest.finalize()), sample.extracted);

    let disassembly = run(bundle, &["ybn", "disasm"], &[]);
    assert_eq!(lines(&disassembly.stdout).count(), sample.instructions);
    assert_eq!(
        lines(&disassembly.stdout)
            .filter(|line| line.split(|&byte| byte == b'\t').nth(3) == Some(b"WORD"))
            .count(),
        sample.words
    );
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

    verify_bundle(
        &bundle,
        &Sample {
            directory: "",
            name: "bn.ypf",
            version: 481,
            count: 425,
            listing: build.listing,
            extracted: build.extracted,
            instructions: build.instructions,
            words: build.words,
        },
    );

    verify_opening(&game, "1", 20, 20, 1, OPENING_SHA256);
}
