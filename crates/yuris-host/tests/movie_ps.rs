use std::io::{self, Cursor, Read, Seek, SeekFrom};

use yuris_host::movie::{PacketKind, ProgramStream, Timestamp};

fn stamp(prefix: u8, value: u64) -> [u8; 5] {
    [
        (prefix << 4) | (((value >> 30) as u8 & 7) << 1) | 1,
        (value >> 22) as u8,
        (((value >> 15) as u8 & 127) << 1) | 1,
        (value >> 7) as u8,
        ((value as u8 & 127) << 1) | 1,
    ]
}

fn pack(scr: u64) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0xba];
    out.extend(stamp(2, scr));
    out.extend([0x80, 0, 1]);
    out
}

fn pes(id: u8, pts: Option<u64>, dts: Option<u64>, data: &[u8]) -> Vec<u8> {
    let mut header = match (pts, dts) {
        (Some(pts), Some(dts)) => [stamp(3, pts), stamp(1, dts)].concat(),
        (Some(pts), None) => stamp(2, pts).to_vec(),
        (None, None) => vec![0x0f],
        _ => unreachable!(),
    };
    header.extend(data);
    let mut out = vec![0, 0, 1, id];
    out.extend((header.len() as u16).to_be_bytes());
    out.extend(header);
    out
}

#[test]
fn timestamps_preserve_decode_order_and_the_33_bit_wrap() {
    let wrap = 1_u64 << 33;
    let mut bytes = pack(wrap - 90);
    bytes.extend(pes(0xe0, Some(wrap - 30), Some(wrap - 60), b"first"));
    bytes.extend(pack(0));
    bytes.extend(pes(0xc0, Some(10), None, b"audio"));
    bytes.extend(pes(0xe0, Some(30), Some(0), b"second"));
    bytes.extend([0, 0, 1, 0xb9]);
    let mut stream = ProgramStream::new(Cursor::new(bytes));
    let first = stream.next_packet().unwrap().unwrap();
    assert_eq!(first.kind, PacketKind::Video(0));
    assert_eq!(first.pts, Some(Timestamp(-30)));
    assert_eq!(first.dts, Some(Timestamp(-60)));
    assert_eq!(first.scr, Some(Timestamp(-90)));
    assert_eq!(first.data, b"first");
    let audio = stream.next_packet().unwrap().unwrap();
    assert_eq!(audio.kind, PacketKind::Audio(0));
    assert_eq!(audio.pts, Some(Timestamp(10)));
    let second = stream.next_packet().unwrap().unwrap();
    assert_eq!(second.pts, Some(Timestamp(30)));
    assert_eq!(second.dts, Some(Timestamp(0)));
    assert!(stream.next_packet().unwrap().is_none());
    stream.rewind().unwrap();
    assert_eq!(stream.next_packet().unwrap().unwrap(), first);
}

#[test]
fn a_wrap_after_hours_of_continuous_clock_does_not_reset_the_epoch() {
    let wrap = 1_u64 << 33;
    let mut bytes = Vec::new();
    for value in [0, wrap / 3, 2 * wrap / 3, wrap - 90, wrap] {
        bytes.extend(pack(value % wrap));
        bytes.extend(pes(0xc0, Some((value + 10) % wrap), None, b"audio"));
    }
    let mut stream = ProgramStream::new(Cursor::new(bytes));
    for value in [0, wrap / 3, 2 * wrap / 3, wrap - 90, wrap] {
        assert_eq!(
            stream.next_packet().unwrap().unwrap().pts,
            Some(Timestamp((value + 10) as i64))
        );
    }
}

struct Chunks(Cursor<Vec<u8>>);

impl Read for Chunks {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let length = output.len().min(3);
        self.0.read(&mut output[..length])
    }
}

impl Seek for Chunks {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.0.seek(position)
    }
}

#[test]
fn chunk_boundaries_stuffing_system_headers_and_private_packets() {
    let mut bytes = pack(120);
    bytes.extend([0, 0, 1, 0xbb, 0, 6, 0x80, 0, 1, 0, 0x21, 0x7f]);
    for id in [0xbe, 0xbf, 0xbd] {
        bytes.extend([0, 0, 1, id, 0, 3, 7, 8, 9]);
    }
    // MPEG-1 stuffing and optional STD-buffer fields precede the PTS.
    let data = pes(0xe2, None, None, &[0, 0, 1, 0xb3, 17]);
    bytes.extend(&data[..6]);
    bytes.extend([0xff, 0xff, 0x40, 0]);
    bytes.extend(&data[6..]);
    let end = bytes.len() - data.len() - 4;
    let length = (data.len() - 6 + 4) as u16;
    bytes[end + 4..end + 6].copy_from_slice(&length.to_be_bytes());
    let mut stream = ProgramStream::new(Chunks(Cursor::new(bytes)));
    let packet = stream.next_packet().unwrap().unwrap();
    assert_eq!(packet.kind, PacketKind::Video(2));
    assert_eq!(packet.data, [0, 0, 1, 0xb3, 17]);
    assert_eq!(packet.pts, None);
    assert!(stream.next_packet().unwrap().is_none());
}

#[test]
fn bad_lengths_and_timestamp_markers_are_errors() {
    let mut valid = pack(90);
    valid.extend(pes(0xe0, Some(123), None, b"payload"));
    for length in [0_u16, 1, 4] {
        let mut bytes = valid.clone();
        bytes[16..18].copy_from_slice(&length.to_be_bytes());
        assert!(
            ProgramStream::new(Cursor::new(bytes))
                .next_packet()
                .is_err()
        );
    }
    let mut bytes = valid.clone();
    bytes[18] &= !1;
    assert!(
        ProgramStream::new(Cursor::new(bytes))
            .next_packet()
            .is_err()
    );
    for length in 1..valid.len() {
        // Every nonempty prefix ends inside a pack or PES. A complete pack
        // alone is allowed to have no elementary streams.
        let mut stream = ProgramStream::new(Cursor::new(&valid[..length]));
        let result = stream.next_packet();
        if (12..=14).contains(&length) {
            assert!(result.unwrap().is_none());
        } else if let Ok(Some(packet)) = result {
            assert!(packet.truncated);
            assert!(stream.next_packet().is_err());
            assert!(stream.next_packet().unwrap().is_none());
        } else {
            assert!(result.is_err(), "prefix {length}");
        }
    }
}

#[test]
fn zero_padding_after_a_complete_packet_is_a_clean_end() {
    for count in [1, 2, 3, 2048] {
        let mut bytes = pack(90);
        bytes.extend(pes(0xc0, None, None, b"audio"));
        bytes.resize(bytes.len() + count, 0);
        let mut stream = ProgramStream::new(Cursor::new(bytes));
        assert_eq!(stream.next_packet().unwrap().unwrap().data, b"audio");
        assert!(stream.next_packet().unwrap().is_none());
    }
}

#[test]
fn a_truncated_pes_yields_its_available_payload_before_one_terminal_error() {
    let mut bytes = pack(90);
    bytes.extend(pes(0xe0, Some(123), None, b"available"));
    bytes[16..18].copy_from_slice(&u16::MAX.to_be_bytes());
    let mut stream = ProgramStream::new(Cursor::new(bytes));
    let packet = stream.next_packet().unwrap().unwrap();
    assert_eq!(packet.data, b"available");
    assert!(packet.truncated);
    assert_eq!(
        stream.next_packet().unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
    assert!(stream.next_packet().unwrap().is_none());
}

#[test]
fn mpeg2_pack_is_classified_as_unsupported() {
    let error = ProgramStream::new(Cursor::new([0, 0, 1, 0xba, 0x44]))
        .next_packet()
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Unsupported);
}

#[test]
fn deterministic_corruption_always_makes_progress() {
    let mut valid = pack(9000);
    valid.extend(pes(0xc1, Some(123), None, b"audio"));
    valid.extend(pes(0xe0, Some(145), Some(123), b"video"));
    let mut seed = 0x7c3a_94d1_u32;
    for _ in 0..4096 {
        let mut bytes = valid.clone();
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let position = seed as usize % bytes.len();
        bytes[position] ^= (seed >> 8) as u8;
        let limit = bytes.len();
        let mut stream = ProgramStream::new(Cursor::new(bytes));
        for count in 0..=limit {
            match stream.next_packet() {
                Ok(Some(_)) => assert!(count < limit),
                Ok(None) | Err(_) => break,
            }
        }
    }
}

#[test]
fn rewinding_after_a_whole_clock_period_restores_the_first_epoch() {
    let third = (1_u64 << 33) / 3;
    let mut bytes = Vec::new();
    for scr in [0, third, 2 * third, 30] {
        bytes.extend(pack(scr));
        bytes.extend(pes(0xe0, Some(scr), None, b"x"));
    }
    let mut stream = ProgramStream::new(Cursor::new(bytes));
    let read = |stream: &mut ProgramStream<_>| {
        (0..4)
            .map(|_| stream.next_packet().unwrap().unwrap().pts.unwrap().0)
            .collect::<Vec<_>>()
    };
    let first = read(&mut stream);
    assert_eq!(first[0], 0);
    assert_eq!(first[3], (1 << 33) + 30);
    stream.rewind().unwrap();
    assert_eq!(read(&mut stream), first);
}

struct Interrupted {
    inner: Cursor<Vec<u8>>,
    calls: usize,
    every: usize,
}

impl Read for Interrupted {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        if self.calls.is_multiple_of(self.every) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        // One byte at a time reaches every place that reads.
        let count = out.len().min(1);
        self.inner.read(&mut out[..count])
    }
}

impl Seek for Interrupted {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.inner.seek(to)
    }
}

#[test]
fn interrupted_reads_are_retried_everywhere() {
    for every in 2..8 {
        let mut bytes = pack(90);
        bytes.extend(pes(0xe0, Some(123), None, b"first"));
        bytes.extend(pack(180));
        bytes.extend(pes(0xe0, Some(223), None, b"second"));
        let mut stream = ProgramStream::new(Interrupted {
            inner: Cursor::new(bytes),
            calls: 0,
            every,
        });
        for expected in [&b"first"[..], b"second"] {
            assert_eq!(stream.next_packet().unwrap().unwrap().data, expected);
        }
        assert!(stream.next_packet().unwrap().is_none());
    }
}

struct Counted {
    inner: Cursor<Vec<u8>>,
    read: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Read for Counted {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(out)?;
        self.read
            .fetch_add(count, std::sync::atomic::Ordering::Relaxed);
        Ok(count)
    }
}

impl Seek for Counted {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.inner.seek(to)
    }
}

#[test]
fn bad_packet_headers_do_not_read_their_whole_declared_length() {
    let mut bytes = pack(90);
    for _ in 0..32768 {
        bytes.extend([0, 0, 1, 0xe0, 0xff, 0xff]);
    }
    bytes.extend(pack(180));
    bytes.extend(pes(0xe0, Some(223), None, b"found"));
    let size = bytes.len();
    let read = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut stream = ProgramStream::new(Counted {
        inner: Cursor::new(bytes),
        read: read.clone(),
    });
    loop {
        match stream.next_packet() {
            Ok(Some(packet)) => {
                assert_eq!(packet.data, b"found");
                break;
            }
            Ok(None) => panic!("the last packet was skipped"),
            Err(error) => assert_eq!(error.kind(), io::ErrorKind::InvalidData),
        }
    }
    let read = read.load(std::sync::atomic::Ordering::Relaxed);
    assert!(read <= 2 * size, "{read} of {size}");
}

#[test]
fn a_wrong_byte_in_a_later_pack_is_not_mpeg2() {
    for first in [0x61, 0x44, 0x65] {
        let mut bytes = pack(90);
        bytes.extend(pes(0xe0, Some(123), None, b"first"));
        let mut bad = pack(180);
        bad[4] = first;
        bytes.extend(bad);
        bytes.extend(pes(0xe0, Some(223), None, b"second"));
        let mut stream = ProgramStream::new(Cursor::new(bytes));
        assert_eq!(stream.next_packet().unwrap().unwrap().data, b"first");
        assert_eq!(
            stream.next_packet().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(stream.next_packet().unwrap().unwrap().data, b"second");
        assert!(stream.next_packet().unwrap().is_none());
    }
}

#[test]
fn a_bad_system_header_length_only_loses_the_header() {
    for length in [5_u16, 7, 225, 0x800c, 0xffff] {
        let mut bytes = pack(90);
        bytes.extend([0, 0, 1, 0xbb]);
        bytes.extend(length.to_be_bytes());
        bytes.extend([0x80, 0, 1, 4, 0x21, 0xff]);
        bytes.extend(pes(0xe0, Some(123), None, b"kept"));
        let mut stream = ProgramStream::new(Cursor::new(bytes));
        assert_eq!(
            stream.next_packet().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(stream.next_packet().unwrap().unwrap().data, b"kept");
        assert!(stream.next_packet().unwrap().is_none());
    }
}
