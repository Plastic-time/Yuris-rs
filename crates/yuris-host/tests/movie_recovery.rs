use std::io::{Cursor, Read, Seek, SeekFrom};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use yuris_host::movie::{FailureClass, MovieDecoder};

fn pes(id: u8, data: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, id];
    bytes.extend(((data.len() + 1) as u16).to_be_bytes());
    bytes.push(15);
    bytes.extend(data);
    bytes
}

fn movie() -> Vec<u8> {
    let mut bytes = Vec::new();
    for temporal in 0..24_u16 {
        bytes.extend([0, 0, 1, 0xba, 0x21, 0, 1, 0, 1, 0x80, 0, 1]);
        let mut video = vec![0, 0, 1, 0xb3, 1, 0, 0x10, 0x13, 0xff, 0xff, 0xe0, 0xa0];
        video.extend([0, 0, 1, 0]);
        video.extend(((u32::from(temporal) << 22) | (4 << 19) | (65535 << 3)).to_be_bytes());
        video.extend([0, 0, 1, 1, 0x43, 0x92, 0x40, 0x80]);
        bytes.extend(pes(0xe0, &video));
        let mut audio = vec![0; 384];
        audio[..4].copy_from_slice(&0xfffd_8400_u32.to_be_bytes());
        bytes.extend(pes(0xc0, &audio));
    }
    bytes.extend([0, 0, 1, 0xb9]);
    bytes
}

fn positions(bytes: &[u8], code: u8) -> Vec<usize> {
    bytes
        .windows(4)
        .enumerate()
        .filter_map(|(i, b)| (b == [0, 0, 1, code]).then_some(i))
        .collect()
}

fn count(bytes: Vec<u8>, expected: usize, damaged: bool) {
    for full in [false, true] {
        let mut movie = if full {
            MovieDecoder::open_with_duration(Cursor::new(bytes.clone()), Cursor::new(bytes.clone()))
        } else {
            MovieDecoder::open(Cursor::new(bytes.clone()), Cursor::new(bytes.clone()))
        }
        .unwrap();
        let mut frames = 0;
        for _ in 0..128 {
            match movie.next_video() {
                Ok(Some(_)) => frames += 1,
                Ok(None) => break,
                Err(e) => {
                    if e.class == FailureClass::Fatal {
                        assert_eq!(e.kind(), std::io::ErrorKind::UnexpectedEof);
                        assert!(movie.next_video().unwrap().is_none());
                        break;
                    }
                }
            }
        }
        assert_eq!(frames, expected);
        let diagnostics = movie.diagnostics();
        if damaged {
            assert!(diagnostics.total > 0);
            assert!(!diagnostics.issues.is_empty());
            assert!(diagnostics.issues.iter().all(|i| !i.message.is_empty()));
        } else {
            assert_eq!(diagnostics.total, 0);
        }
    }
}

#[test]
fn unified_open_recovers_pack_picture_sequence_and_unknown_codes() {
    let original = movie();
    count(original.clone(), 24, false);
    for index in [1, 5, 20] {
        let mut bytes = original.clone();
        let offset = positions(&bytes, 0)[index];
        bytes[offset + 5] &= 0xc7;
        count(bytes, 23, true);
    }
    for index in [0, 1, 2] {
        let mut bytes = original.clone();
        let offset = positions(&bytes, 0xb3)[index];
        bytes[offset + 7] &= 0xf0;
        count(bytes, if index == 0 { 23 } else { 24 }, true);
    }
    for index in [1, 4] {
        let mut bytes = original.clone();
        let offset = positions(&bytes, 0xba)[index];
        bytes[offset + 4] &= 0xfe;
        count(bytes, 24, true);
        let mut bytes = original.clone();
        bytes.splice(offset..offset, [0, 0, 1, 0xb0]);
        count(bytes, 24, true);
    }
}

#[test]
fn unified_open_keeps_complete_video_before_a_truncated_audio_tail() {
    let original = movie();
    for cut in [1, 2, 7, 100, 1000, 3000, original.len() / 2] {
        let bytes = original[..original.len() - cut].to_vec();
        let expected = positions(&bytes, 0).len();
        count(bytes, expected, true);
    }
}

struct Counted {
    inner: Cursor<Vec<u8>>,
    count: Arc<AtomicUsize>,
}

#[test]
fn a_headerless_audio_only_movie_leaves_video_discovery_pending_then_reports_absence() {
    let mut audio = vec![0; 384];
    audio[..4].copy_from_slice(&0xfffd_8400_u32.to_be_bytes());
    let mut bytes = pes(0xc3, &audio.repeat(2));
    for _ in 0..64 {
        bytes.extend([0, 0, 1, 0xbe, 0xff, 0xff]);
        bytes.extend([0x55; 65535]);
    }
    bytes.extend([0, 0, 1, 0xb9]);
    let count = Arc::new(AtomicUsize::new(0));
    let source = || Counted {
        inner: Cursor::new(bytes.clone()),
        count: count.clone(),
    };
    let mut movie = MovieDecoder::open(source(), source()).unwrap();
    assert!(count.load(Ordering::Relaxed) < 2 * 1024 * 1024);
    assert_eq!(movie.pending_streams(), [true, false]);
    assert!(movie.next_video().unwrap().is_none());
    assert_eq!(movie.pending_streams(), [false, false]);
    assert!(movie.diagnostics().video_failure.is_some());
    let after = count.load(Ordering::Relaxed);
    assert!(movie.next_video().unwrap().is_none());
    assert_eq!(count.load(Ordering::Relaxed), after);
    assert_eq!(movie.next_audio().unwrap().unwrap().offset, 0);
}

#[test]
fn fast_open_defers_an_unknown_late_track_without_reading_the_whole_file() {
    let original = movie();
    let first = positions(&original, 0xe0)[0];
    let length = u16::from_be_bytes([original[first + 4], original[first + 5]]) as usize;
    let mut bytes = original[first..first + 6 + length].to_vec();
    // Parsing a long user-data unit must finish before the demuxer decides
    // whether to keep searching for another track beyond its probe budget.
    let picture = positions(&bytes, 0)[0];
    bytes.splice(
        picture..picture,
        [0, 0, 1, 0xb2]
            .into_iter()
            .chain(std::iter::repeat_n(0x55, 60_000)),
    );
    bytes[4..6].copy_from_slice(&u16::try_from(length + 60_004).unwrap().to_be_bytes());
    for _ in 0..64 {
        bytes.extend([0, 0, 1, 0xbe, 0xff, 0xff]);
        bytes.extend([0x55; 65535]);
    }
    let mut audio = vec![0; 384];
    audio[..4].copy_from_slice(&0xfffd_8400_u32.to_be_bytes());
    bytes.extend(pes(0xc2, &audio.repeat(2)));
    bytes.extend([0, 0, 1, 0xb9]);
    let count = Arc::new(AtomicUsize::new(0));
    let source = || Counted {
        inner: Cursor::new(bytes.clone()),
        count: count.clone(),
    };
    let mut movie = MovieDecoder::open(source(), source()).unwrap();
    assert!(count.load(Ordering::Relaxed) < 2 * 1024 * 1024);
    assert!(movie.metadata().video.is_some());
    assert!(movie.metadata().audio.is_none());
    assert_eq!(movie.pending_streams(), [false, true]);
    assert!(movie.diagnostics().audio_failure.is_none());
    assert_eq!(movie.next_audio().unwrap().unwrap().sample_rate, 48000);
    assert!(movie.metadata().audio.is_some());
    assert_eq!(movie.pending_streams(), [false, false]);
    movie.rewind().unwrap();
    assert_eq!(movie.next_audio().unwrap().unwrap().offset, 0);
}
impl Read for Counted {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let count = self.inner.read(out)?;
        self.count.fetch_add(count, Ordering::Relaxed);
        Ok(count)
    }
}
impl Seek for Counted {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(to)
    }
}

#[test]
fn duration_reads_one_pass_and_fast_open_does_not_wait_for_the_tail() {
    let unit = movie();
    let mut bytes = unit[..unit.len() - 4].repeat(100);
    bytes.extend([0, 0, 1, 0xb9]);
    let count = Arc::new(AtomicUsize::new(0));
    let source = || Counted {
        inner: Cursor::new(bytes.clone()),
        count: count.clone(),
    };
    let mut fast = MovieDecoder::open(source(), source()).unwrap();
    assert!(fast.metadata().duration.is_none());
    assert!(count.load(Ordering::Relaxed) < bytes.len() / 10);
    fast.scan_duration().unwrap();
    assert!(fast.metadata().duration.is_some());
    count.store(0, Ordering::Relaxed);
    let full = MovieDecoder::open_with_duration(source(), source()).unwrap();
    assert!(full.metadata().duration.is_some());
    assert!(count.load(Ordering::Relaxed) <= bytes.len() + 4);
}

#[test]
fn a_single_stream_system_header_allows_fast_open_without_an_eof_search() {
    let mut bytes = vec![
        0, 0, 1, 0xbb, 0, 9, 0x80, 0, 1, 0, 0x21, 0xff, 0xe0, 0xc0, 0,
    ];
    let unit = movie();
    let mut only_video = Vec::new();
    for offset in positions(&unit, 0xe0) {
        let length = u16::from_be_bytes([unit[offset + 4], unit[offset + 5]]) as usize;
        only_video.extend_from_slice(&unit[offset..offset + 6 + length]);
    }
    bytes.extend(only_video.repeat(1000));
    let count = Arc::new(AtomicUsize::new(0));
    let source = || Counted {
        inner: Cursor::new(bytes.clone()),
        count: count.clone(),
    };
    let movie = MovieDecoder::open(source(), source()).unwrap();
    assert!(movie.metadata().video.is_some());
    assert!(movie.metadata().audio.is_none());
    assert!(count.load(Ordering::Relaxed) < bytes.len() / 10);
}

#[test]
fn fixed_seed_bit_damage_and_every_prefix_terminate_at_the_unified_boundary() {
    let original = movie();
    let mut seed = 0x7c21_9289_u32;
    // Every case fits in one input buffer. Allow the four-byte format sniff,
    // up to three discovery passes, and one video traversal. Scheduling delays
    // do not change this byte budget or the decode-call limits below.
    assert!(original.len() <= 16 * 1024);
    for index in 0..200 {
        let mut bytes = original.clone();
        for _ in 0..8 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let offset = 12 + seed as usize % (bytes.len() - 12);
            bytes[offset] ^= 1 << ((seed >> 16) & 7);
        }
        let read = Arc::new(AtomicUsize::new(0));
        let source = || Counted {
            inner: Cursor::new(bytes.clone()),
            count: read.clone(),
        };
        if let Ok(mut movie) = MovieDecoder::open_with_duration(source(), source()) {
            let mut ended = false;
            for _ in 0..128 {
                if matches!(movie.next_video(), Ok(None)) {
                    ended = true;
                    break;
                }
            }
            assert!(ended, "mutation {index}");
        }
        assert!(
            (bytes.len().min(4)..=4 * bytes.len() + 4).contains(&read.load(Ordering::Relaxed)),
            "read budget for mutation {index}"
        );
    }
    for end in 0..500 {
        let bytes = original[..end].to_vec();
        let read = Arc::new(AtomicUsize::new(0));
        let source = || Counted {
            inner: Cursor::new(bytes.clone()),
            count: read.clone(),
        };
        if let Ok(mut movie) = MovieDecoder::open_with_duration(source(), source()) {
            for _ in 0..16 {
                if matches!(movie.next_video(), Ok(None)) {
                    break;
                }
            }
            assert!(movie.next_video().unwrap().is_none());
        }
        assert!(
            (bytes.len().min(4)..=4 * bytes.len() + 4).contains(&read.load(Ordering::Relaxed)),
            "read budget for prefix {end}"
        );
    }
}

struct Failing {
    inner: Cursor<Vec<u8>>,
    kind: std::io::ErrorKind,
}
impl Read for Failing {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let remaining = 512_u64.saturating_sub(self.inner.position()) as usize;
        if remaining == 0 {
            return Err(std::io::Error::new(self.kind, "injected source failure"));
        }
        let size = out.len().min(remaining);
        self.inner.read(&mut out[..size])
    }
}
impl Seek for Failing {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(to)
    }
}

#[test]
fn actual_io_errors_cannot_be_mistaken_for_recoverable_syntax_or_eof() {
    use std::io::ErrorKind;
    for kind in [
        ErrorKind::PermissionDenied,
        ErrorKind::InvalidData,
        ErrorKind::UnexpectedEof,
    ] {
        let source = || Failing {
            inner: Cursor::new(movie()),
            kind,
        };
        let error = MovieDecoder::open_with_duration(source(), source())
            .err()
            .unwrap();
        assert_eq!(error.kind(), kind);
    }
}

#[test]
fn an_unusable_audio_track_does_not_hide_usable_video() {
    let mut bytes = movie();
    for offset in positions(&bytes, 0xc0) {
        bytes[offset + 7] = 0;
    }
    let movie =
        MovieDecoder::open_with_duration(Cursor::new(bytes.clone()), Cursor::new(bytes)).unwrap();
    assert!(movie.metadata().video.is_some());
    assert!(movie.metadata().audio.is_none());
    assert!(movie.diagnostics().audio_failure.is_some());
}
