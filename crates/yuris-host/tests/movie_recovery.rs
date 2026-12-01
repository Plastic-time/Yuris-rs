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
    let mut movie =
        MovieDecoder::open_with_duration(Cursor::new(bytes.clone()), Cursor::new(bytes)).unwrap();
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
    let bytes = movie().repeat(100);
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
