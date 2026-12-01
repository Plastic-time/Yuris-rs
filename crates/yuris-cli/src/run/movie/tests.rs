use super::*;
use std::{fs, path::PathBuf};
use yuris_core::vm::MovieRect;

#[test]
fn census_movie_commands_in_opt_in_script_archives() {
    use crate::ybn::source::{COMMANDS, Source};
    use yuris_core::ybn::Commands;
    let Some(paths) = std::env::var_os("YURIS_MOVIE_CENSUS") else {
        return;
    };
    for (index, path) in std::env::split_paths(&paths).enumerate() {
        let mut source = Source::open(&path).unwrap();
        let bytes = source.required(COMMANDS).unwrap();
        let commands = Commands::read(&bytes).unwrap();
        let names = source.scripts();
        let mut keys = std::collections::BTreeMap::new();
        let mut counts = [0_u64; 6];
        let mut instructions = 0_u64;
        for name in &names {
            let script = source.script(name, &names, &commands, &mut keys).unwrap();
            for instruction in script.instructions() {
                instructions += 1;
                let command = commands.get(instruction.opcode).unwrap();
                for (slot, name) in [
                    b"MOVIE".as_slice(),
                    b"MOVIEEND",
                    b"MOVIEINFO",
                    b"MOVIE2",
                    b"MOVIE2END",
                    b"MOVIE2INFO",
                ]
                .into_iter()
                .enumerate()
                {
                    counts[slot] += u64::from(command.name == name);
                }
            }
        }
        println!(
            "sample={index} scripts={} instructions={instructions} counts={counts:?}",
            names.len()
        );
    }
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        for i in 0..1000 {
            let path = std::env::temp_dir().join(format!("yuris-movie-{}-{i}", std::process::id()));
            if fs::create_dir(&path).is_ok() {
                fs::create_dir(path.join("pac")).unwrap();
                return Self(path);
            }
        }
        panic!("no movie scratch directory");
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let path = self.0.canonicalize().unwrap();
        assert_eq!(
            path.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&format!("yuris-movie-{}-", std::process::id()))
        );
        fs::remove_dir_all(path).unwrap();
    }
}

fn generated_movie() -> Vec<u8> {
    let mut es = vec![
        0, 0, 1, 0xb3, 1, 0, 0x10, 0x13, 0xff, 0xff, 0xe0, 0xa0, 0, 0, 1, 0,
    ];
    // A D-picture with zero DC differences in all six blocks.
    let mut fields = Vec::new();
    let mut put = |value: u32, count: usize| {
        for i in (0..count).rev() {
            fields.push(((value >> i) & 1) as u8);
        }
    };
    put(0, 10);
    put(4, 3);
    put(65535, 16);
    put(0, 1);
    for part in fields.chunks(8) {
        es.push(part.iter().fold(0, |n, &b| n * 2 + b) << (8 - part.len()));
    }
    es.extend([0, 0, 1, 1, 0x43, 0x92, 0x40, 0x80, 0, 0, 1, 0xb7]);
    let mut ps = vec![0, 0, 1, 0xba, 0x21, 0, 1, 0, 1, 0x80, 0, 1, 0, 0, 1, 0xe0];
    ps.extend(((es.len() + 5) as u16).to_be_bytes());
    ps.extend([0x21, 0, 1, 0, 1]);
    ps.extend(es);
    ps
}

#[test]
fn loose_movies_share_sound_path_rules_and_are_reopened_without_reparsing() {
    let dir = Scratch::new();
    fs::write(dir.0.join("pac/Clip.ypf"), generated_movie()).unwrap();
    let assets = Assets::new(&dir.0).unwrap();
    let file = assets.loose_native_file(b"PAC/CLIP.YPF").unwrap().unwrap();
    assert_eq!(file.name, b"pac\\clip.ypf");
    let mut host = MovieHost::default();
    let result = host
        .event(MovieEvent::Prepare {
            backend: MovieBackend::Mci,
            generation: 1,
            file: &file,
            rect: MovieRect::default(),
            volume: 256,
        })
        .unwrap();
    assert_eq!(result, MovieReply::Opened { duration_ms: 40 });
    fs::remove_file(&file.path).unwrap();
    assert_eq!(
        host.event(MovieEvent::Play {
            backend: MovieBackend::Mci,
            generation: 2,
            file: Some(&file),
            rect: MovieRect::default(),
            volume: 256,
            reuse: true
        })
        .unwrap(),
        result
    );
    assert_eq!(
        host.event(MovieEvent::Play {
            backend: MovieBackend::DirectShow,
            generation: 3,
            file: Some(&file),
            rect: MovieRect::default(),
            volume: 256,
            reuse: false
        })
        .unwrap(),
        MovieReply::Failed(MovieFailure::Missing)
    );
}

#[test]
fn generated_fixture_is_a_complete_undamaged_picture() {
    let bytes = generated_movie();
    let mut decoder = MovieDecoder::open(
        std::io::Cursor::new(bytes.clone()),
        std::io::Cursor::new(bytes),
    )
    .unwrap();
    let frame = decoder.next_video().unwrap().unwrap();
    assert!(!frame.damaged);
    assert!(
        frame
            .y
            .iter()
            .chain(&frame.cb)
            .chain(&frame.cr)
            .all(|&v| v == 128)
    );
}

#[test]
fn codec_uses_five_zero_filled_bytes_and_does_not_probe_a_decoder() {
    let dir = Scratch::new();
    let assets = Assets::new(&dir.0).unwrap();
    assert_eq!(codec(&assets, b"pac/missing.ypf").unwrap(), 0);
    for (bytes, expected) in [
        (vec![], 255),
        (vec![0, 0, 1, 0xba], 255),
        (vec![0, 0, 1, 0xba, 0x20], 1),
        (vec![0, 0, 1, 0xba, 0x40], 2),
        (vec![0x30, 0x26, 0xb2, 0x75, 0], 255),
    ] {
        fs::write(dir.0.join("pac/header.ypf"), bytes).unwrap();
        assert_eq!(codec(&assets, b"pac/header.ypf").unwrap(), expected);
    }
    for name in [
        b"".as_slice(),
        b"../outside",
        b"pac/header.ypf\0",
        b"/absolute",
    ] {
        assert!(assets.loose_native_file(name).ok().flatten().is_none());
    }
}

#[test]
fn a_real_archive_signature_is_not_treated_as_playable_movie_data() {
    let dir = Scratch::new();
    fs::write(dir.0.join("pac/container.ypf"), b"YPF\0not a movie").unwrap();
    let assets = Assets::new(&dir.0).unwrap();
    let file = assets
        .loose_native_file(b"pac/container.ypf")
        .unwrap()
        .unwrap();
    let reply = MovieHost::default()
        .event(MovieEvent::Play {
            backend: MovieBackend::DirectShow,
            generation: 1,
            file: Some(&file),
            rect: MovieRect::default(),
            volume: 256,
            reuse: false,
        })
        .unwrap();
    assert_eq!(reply, MovieReply::Failed(MovieFailure::Unsupported));
}
