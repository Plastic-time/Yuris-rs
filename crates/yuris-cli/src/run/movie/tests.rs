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

#[test]
fn capture_system_movie_for_an_external_reference() {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    let (Some(path), Some(output)) = (
        std::env::var_os("YURIS_SYSTEM_CAPTURE"),
        std::env::var_os("YURIS_SYSTEM_CAPTURE_OUT"),
    ) else {
        return;
    };
    let output = PathBuf::from(output);
    std::fs::create_dir(&output).unwrap();
    let create = |name| {
        std::io::BufWriter::new(
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output.join(name))
                .unwrap(),
        )
    };
    let mut video_log = create("video.tsv");
    let mut audio_log = create("audio.tsv");
    let mut audio_data = create("audio.f32");
    let mut movie =
        MovieDecoder::open(File::open(&path).unwrap(), File::open(&path).unwrap()).unwrap();
    let mut frames = 0_u64;
    while let Some(frame) = movie.next_video().unwrap() {
        let mut hash = Sha256::new();
        for (plane, stride, width, height) in [
            (
                &frame.y,
                frame.stride,
                frame.width as usize,
                frame.height as usize,
            ),
            (
                &frame.cb,
                frame.chroma_stride,
                frame.width.div_ceil(2) as usize,
                frame.height.div_ceil(2) as usize,
            ),
            (
                &frame.cr,
                frame.chroma_stride,
                frame.width.div_ceil(2) as usize,
                frame.height.div_ceil(2) as usize,
            ),
        ] {
            for row in plane.chunks_exact(stride).take(height) {
                hash.update(&row[..width]);
            }
        }
        writeln!(
            video_log,
            "{}\t{}\t{}\t{}\t{}\t{:x}",
            frames,
            frame.timing.pts.ticks(),
            frame.timing.pts.rate(),
            frame.width,
            frame.height,
            hash.finalize()
        )
        .unwrap();
        frames += 1;
    }
    let mut blocks = 0_u64;
    let mut values = 0_u64;
    let mut hash = Sha256::new();
    while let Some(block) = movie.next_audio().unwrap() {
        writeln!(
            audio_log,
            "{}\t{}\t{}\t{}\t{}\t{}",
            blocks,
            block.timing.pts.ticks(),
            block.timing.pts.rate(),
            block.samples.len() / usize::from(block.channels),
            block.sample_rate,
            block.channels
        )
        .unwrap();
        for value in &block.samples {
            let bytes = value.to_le_bytes();
            hash.update(bytes);
            audio_data.write_all(&bytes).unwrap();
        }
        blocks += 1;
        values += block.samples.len() as u64;
    }
    writeln!(create("audio.sha256"), "{:x}", hash.finalize()).unwrap();
    eprintln!(
        "captured video={frames} audio_blocks={blocks} audio_values={values} diagnostics={:?}",
        movie.diagnostics()
    );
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
fn disabled_device_duration_fallback_pumps_messages_while_the_worker_opens() {
    let dir = Scratch::new();
    fs::write(dir.0.join("pac/movie.mpg"), generated_movie()).unwrap();
    let assets = Assets::new(&dir.0).unwrap();
    let file = assets.loose_native_file(b"pac/movie.mpg").unwrap().unwrap();
    let mut host = MovieHost::default();
    let mut pumps = 0;
    let reply = host
        .event_pumped(
            MovieEvent::Play {
                backend: MovieBackend::DirectShow,
                generation: 1,
                file: Some(&file),
                rect: MovieRect::default(),
                volume: 256,
                reuse: false,
            },
            || {
                pumps += 1;
                Ok(true)
            },
        )
        .unwrap();
    assert!(pumps > 0);
    assert_eq!(reply, MovieReply::Opened { duration_ms: 40 });
    assert!(!host.opening.load(std::sync::atomic::Ordering::Acquire));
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
fn movie_paths_preserve_cp932_trail_bytes_and_shared_whitespace_rules() {
    let dir = Scratch::new();
    fs::write(dir.0.join("pac/\u{8868}.ypf"), generated_movie()).unwrap();
    let assets = Assets::new(&dir.0).unwrap();
    let file = assets
        .loose_native_file(b"PAC/\x95\x5c.YPF")
        .unwrap()
        .unwrap();
    assert_eq!(file.name, b"pac\\\x95\x5c.ypf");
    assert_eq!(
        crate::run::assets::canonical_name(b"Clip.YPF \t").unwrap(),
        b"clip.ypf \t"
    );
    assert!(assets.loose_native_file(b"").unwrap().is_none());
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
        (vec![0, 0, 1, 0xba, 0x1f], 255),
        (vec![0, 0, 1, 0xba, 0x20], 1),
        (vec![0, 0, 1, 0xba, 0x2f], 1),
        (vec![0, 0, 1, 0xba, 0x30], 255),
        (vec![0, 0, 1, 0xba, 0x40], 2),
        (vec![0, 0, 1, 0xba, 0x7f], 2),
        (vec![0, 0, 1, 0xba, 0x80], 255),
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

#[test]
fn durations_round_up_and_negative_ones_fail() {
    let metadata = |ticks, rate| MovieMetadata {
        video: None,
        audio: None,
        start: MediaTime::default(),
        duration: Some(MediaTime::new(ticks, rate).unwrap()),
    };
    for (ticks, duration_ms) in [(0, 0), (1, 1), (90, 1), (91, 2), (90_000, 1000)] {
        assert_eq!(
            reply(&metadata(ticks, 90_000)).unwrap(),
            MovieReply::Opened { duration_ms }
        );
    }
    assert_eq!(
        reply(&metadata(-1, 90_000)).unwrap(),
        MovieReply::Failed(MovieFailure::Invalid)
    );
}

#[test]
fn a_prepared_slot_answers_only_for_its_file_and_is_lost_when_reopening_fails() {
    let dir = Scratch::new();
    fs::write(dir.0.join("pac/a.ypf"), generated_movie()).unwrap();
    fs::write(dir.0.join("pac/b.ypf"), generated_movie()).unwrap();
    let assets = Assets::new(&dir.0).unwrap();
    let a = assets.loose_native_file(b"pac/a.ypf").unwrap().unwrap();
    let b = assets.loose_native_file(b"pac/b.ypf").unwrap().unwrap();
    let mut host = MovieHost::default();
    let mut send = |file: &MovieFile, play: bool| {
        host.event(if play {
            MovieEvent::Play {
                backend: MovieBackend::Mci,
                generation: 1,
                file: Some(file),
                rect: MovieRect::default(),
                volume: 256,
                reuse: true,
            }
        } else {
            MovieEvent::Prepare {
                backend: MovieBackend::Mci,
                generation: 1,
                file,
                rect: MovieRect::default(),
                volume: 256,
            }
        })
        .unwrap()
    };
    let opened = MovieReply::Opened { duration_ms: 40 };
    let invalid = MovieReply::Failed(MovieFailure::Invalid);
    assert_eq!(send(&a, false), opened);
    assert_eq!(send(&b, true), invalid);
    assert_eq!(send(&a, true), opened);
    fs::remove_file(&a.path).unwrap();
    assert_eq!(send(&a, false), MovieReply::Failed(MovieFailure::Missing));
    assert_eq!(send(&a, true), invalid);
}

#[test]
fn releasing_a_backend_forgets_its_prepared_file() {
    let dir = Scratch::new();
    fs::write(dir.0.join("pac/a.ypf"), generated_movie()).unwrap();
    let assets = Assets::new(&dir.0).unwrap();
    let file = assets.loose_native_file(b"pac/a.ypf").unwrap().unwrap();
    for (released, expected) in [
        (
            MovieBackend::DirectShow,
            MovieReply::Opened { duration_ms: 40 },
        ),
        (MovieBackend::Mci, MovieReply::Failed(MovieFailure::Invalid)),
    ] {
        let mut host = MovieHost::default();
        let backend = MovieBackend::Mci;
        let rect = MovieRect::default();
        for (event, reply) in [
            (
                MovieEvent::Prepare {
                    backend,
                    generation: 1,
                    file: &file,
                    rect,
                    volume: 256,
                },
                MovieReply::Opened { duration_ms: 40 },
            ),
            (
                MovieEvent::Release {
                    backend: released,
                    generation: 1,
                },
                MovieReply::Done,
            ),
            (
                MovieEvent::Play {
                    backend,
                    generation: 2,
                    file: Some(&file),
                    rect,
                    volume: 256,
                    reuse: true,
                },
                expected,
            ),
        ] {
            assert_eq!(host.event(event).unwrap(), reply);
        }
    }
}

#[test]
fn a_movie_without_a_stored_duration_is_measured_by_decoding_it() {
    let bytes = generated_movie();
    let source = || std::io::Cursor::new(bytes.clone());
    let mut movie = MovieDecoder::open(source(), source()).unwrap();
    assert!(movie.metadata().duration.is_none());
    assert_eq!(
        measure(&mut movie).unwrap(),
        Some(MediaTime::new(40, 1000).unwrap())
    );
}

#[test]
fn user_settings_come_from_yscfg_dat_in_the_game_root() {
    let dir = Scratch::new();
    let settings = || {
        MovieHost::new(&Assets::new(&dir.0).unwrap())
            .unwrap()
            .settings
    };
    assert_eq!(settings(), None);
    fs::write(dir.0.join("yscfg.dat"), [7; 300]).unwrap();
    assert_eq!(settings(), Some(vec![7; 128]));
}

#[test]
fn only_a_file_that_opens_is_a_movie_file() {
    let dir = Scratch::new();
    fs::create_dir(dir.0.join("pac/folder.ypf")).unwrap();
    let assets = Assets::new(&dir.0).unwrap();
    assert!(
        assets
            .loose_native_file(b"pac/folder.ypf")
            .unwrap()
            .is_none()
    );
}
