//! Optional generated PS fixture: exercise damage through the public boundary.
use std::io::Cursor;
use yuris_host::movie::{FailureClass, MovieDecoder};

fn find(bytes: &[u8], code: u8, nth: usize) -> usize {
    bytes
        .windows(4)
        .enumerate()
        .filter(|(_, b)| *b == [0, 0, 1, code])
        .nth(nth)
        .unwrap()
        .0
}

fn pictures(bytes: &[u8]) -> usize {
    bytes
        .windows(8)
        .filter(|b| b[..4] == [0, 0, 1, 0] && (1..=4).contains(&((b[5] >> 3) & 7)))
        .count()
}

fn run(name: &str, bytes: Vec<u8>, expect_damage: bool) -> (usize, usize) {
    let mut movie = MovieDecoder::open(Cursor::new(bytes.clone()), Cursor::new(bytes)).unwrap();
    let (mut video, mut audio) = (0, 0);
    let mut finished = false;
    for _ in 0..1000 {
        match movie.next_video() {
            Ok(Some(_)) => video += 1,
            Ok(None) => {
                finished = true;
                break;
            }
            Err(e) => assert!(
                e.class == FailureClass::Recoverable
                    || e.kind() == std::io::ErrorKind::UnexpectedEof
            ),
        }
    }
    assert!(finished);
    finished = false;
    for _ in 0..1000 {
        match movie.next_audio() {
            Ok(Some(_)) => audio += 1,
            Ok(None) => {
                finished = true;
                break;
            }
            Err(_) => {}
        }
    }
    assert!(finished);
    let diagnostic = movie.diagnostics();
    if expect_damage {
        assert!(diagnostic.total > 0, "{name}");
    }
    eprintln!(
        "{name}: video={video} audio={audio} issues={}",
        diagnostic.total
    );
    (video, audio)
}

#[test]
fn generated_interleaved_ps_survives_the_supervised_damage_matrix() {
    let Some(path) = std::env::var_os("YURIS_MOVIE_DAMAGE") else {
        return;
    };
    let bytes = std::fs::read(path).unwrap();
    let clean = run("clean", bytes.clone(), false);
    assert!(clean.0 > 20 && clean.1 > 20);
    for cut in [1, 2, 7, 100, 1000, 3000, bytes.len() / 2] {
        let damaged = bytes[..bytes.len() - cut].to_vec();
        let picture_count = pictures(&damaged);
        assert_eq!(run(&format!("cut-{cut}"), damaged, true).0, picture_count);
    }
    for nth in [1, 5, 20] {
        let mut damaged = bytes.clone();
        let p = find(&damaged, 0, nth);
        damaged[p + 5] &= 0xc7;
        assert_eq!(run(&format!("picture-{nth}"), damaged, true).0, clean.0 - 1);
    }
    for nth in [0, 1, 2] {
        let mut damaged = bytes.clone();
        let p = find(&damaged, 0xb3, nth);
        damaged[p + 7] &= 0xf0;
        let result = run(&format!("sequence-{nth}"), damaged, true);
        assert_eq!(result.1, clean.1);
        if nth != 0 {
            assert_eq!(result.0, clean.0);
        } else {
            let next = find(&bytes, 0xb3, 1);
            let lost = pictures(&bytes[..next]);
            assert_eq!(result.0, clean.0 - lost);
        }
    }
    for nth in [1, 4] {
        let p = find(&bytes, 0xba, nth);
        let mut damaged = bytes.clone();
        damaged[p + 4] ^= 1;
        assert_eq!(run(&format!("pack-{nth}"), damaged, true), clean);
        let mut damaged = bytes.clone();
        damaged.splice(p..p, [0, 0, 1, 0x40, 9, 9]);
        assert_eq!(run(&format!("unknown-{nth}"), damaged, true), clean);
    }
    let mut seed = 0x1234_5678_u64;
    for _ in 0..200 {
        let mut damaged = bytes.clone();
        for _ in 0..8 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let i = seed as usize % damaged.len();
            damaged[i] ^= 1 << ((seed >> 60) & 7);
        }
        assert!(MovieDecoder::open(Cursor::new(damaged.clone()), Cursor::new(damaged)).is_ok());
    }
}
