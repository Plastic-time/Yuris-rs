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

type Payload = (Option<i64>, Vec<u8>);

fn read(bytes: Vec<u8>) -> Vec<Result<Payload, io::ErrorKind>> {
    let mut stream = ProgramStream::new(Cursor::new(bytes));
    let mut out = Vec::new();
    loop {
        match stream.next_packet() {
            Ok(Some(packet)) => out.push(Ok((packet.pts.map(|t| t.0), packet.data))),
            Ok(None) => return out,
            Err(error) => {
                assert!(out.len() < 100);
                out.push(Err(error.kind()));
            }
        }
    }
}

/// The time stamps of one video packet for every pair of pack clock and PTS.
fn times(packets: &[(u64, u64)]) -> Vec<Option<i64>> {
    let mut bytes = Vec::new();
    for &(scr, pts) in packets {
        bytes.extend(pack(scr));
        bytes.extend(pes(0xe0, Some(pts), None, b"x"));
    }
    let packets = read(bytes).into_iter();
    packets.filter_map(Result::ok).map(|p| p.0).collect()
}

#[test]
fn a_time_stamp_far_from_its_pack_clock_is_ignored_unless_the_next_one_agrees() {
    const FAR: u64 = 900_000;
    assert_eq!(times(&[(0, FAR), (0, FAR)]), [Some(900_000); 2]);
    assert_eq!(
        times(&[(0, 0), (0, FAR + 1), (0, 9)]),
        [Some(0), None, Some(9)]
    );
    assert_eq!(
        times(&[(FAR + 5, FAR + 5), (FAR + 5, 4), (FAR + 5, 5)]),
        [Some(900_005), None, Some(5)]
    );
    // The stream disagrees with its packs; one good time stamp ends that.
    let far = 20 * FAR;
    assert_eq!(
        times(&[
            (0, far),
            (0, far + FAR),
            (0, far + 2 * FAR),
            (0, 1),
            (0, far),
            (0, 2 * far),
        ]),
        [
            None,
            Some(18_900_000),
            Some(19_800_000),
            Some(1),
            None,
            None
        ]
    );
    // After a good one the same value has to appear twice again.
    assert_eq!(
        times(&[(0, far), (0, 1), (0, far), (0, far)]),
        [None, Some(1), None, Some(18_000_000)]
    );
    // Every bit of a later time stamp: the ones that move it far are ignored.
    for bit in 0..33 {
        let time = 90_000_u64 ^ (1 << bit);
        let expected = (time.abs_diff(90_000) <= FAR).then_some(time as i64);
        assert_eq!(
            times(&[(90_000, 90_000), (90_000, time), (90_000, 93_000)]),
            [Some(90_000), expected, Some(93_000)],
            "{bit}"
        );
    }
}

#[test]
fn a_presentation_time_far_from_its_decoding_time_is_ignored() {
    for (pts, dts, good) in [
        (900_000, 0, true),
        (900_001, 0, false),
        (0, 900_000, true),
        (0, 900_001, false),
    ] {
        // Without a pack there is no other clock to compare them with.
        let bytes = pes(0xe0, Some(pts), Some(dts), b"x");
        let packet = ProgramStream::new(Cursor::new(bytes))
            .next_packet()
            .unwrap()
            .unwrap();
        assert_eq!(packet.pts.is_some(), good, "{pts} {dts}");
        assert_eq!(packet.dts.is_some(), good, "{pts} {dts}");
    }
}

#[test]
fn streams_are_compared_with_the_pack_clock_separately() {
    let mut bytes = pack(0);
    for id in [0xe0, 0xc0, 0xef, 0xc0] {
        bytes.extend(pes(id, Some(9_000_000), None, b"x"));
    }
    let times: Vec<_> = read(bytes).into_iter().map(|p| p.unwrap().0).collect();
    assert_eq!(times, [None, None, None, Some(9_000_000)]);
}

#[test]
fn a_pack_clock_half_a_period_away_moves_no_time_stamp() {
    let half = 1_u64 << 32;
    assert_eq!(
        times(&[(90, 100), (90 + half, 200), (90, 300), (90, 400)]),
        [Some(100), Some(200), Some(300), Some(400)]
    );
    // Until the next pack a time stamp is compared with the last one.
    assert_eq!(
        times(&[(90, 100), (90 + half, 900_000), (900_000, 900_100)]),
        [Some(100), Some(900_000), Some(900_100)]
    );
    assert_eq!(
        times(&[(90, 100), (90 + half, half), (2_000_000, 2_000_100)]),
        [Some(100), None, Some(2_000_100)]
    );
    let bytes = [pack(90), pack(90 + half), pes(0xe0, Some(100), None, b"x")].concat();
    assert_eq!(
        read(bytes),
        [
            Err(io::ErrorKind::InvalidData),
            Ok((Some(100), b"x".into()))
        ]
    );
    // Damage of the first one only chooses another beginning.
    let moved = times(&[(90 + half, 100), (90, 200), (90, 300), (90, 400)]);
    let moved: Vec<_> = moved.into_iter().flatten().collect();
    assert!(moved.len() >= 3 && moved.windows(2).all(|w| w[1] - w[0] == 100));
}

#[test]
fn a_pack_after_an_end_code_continues_the_stream() {
    const END: [u8; 4] = [0, 0, 1, 0xb9];
    let part = |scr| {
        let mut bytes = pack(scr);
        bytes.extend(pes(0xe0, Some(scr + 10), Some(scr + 5), b"v"));
        bytes
    };
    // Inside a movie the clock goes on.
    let bytes = [part(1000), END.to_vec(), part(2000)].concat();
    assert_eq!(
        read(bytes),
        [Ok((Some(1010), b"v".into())), Ok((Some(2010), b"v".into()))]
    );
    // A joined movie starts over and continues at the last pack, also the
    // third one. Rewinding forgets that.
    let wrap = 1_u64 << 33;
    let joined = [part(1000), END.to_vec(), part(0), part(500), END.to_vec()].concat();
    let joined = [joined, END.to_vec(), part(wrap - 100)].concat();
    let mut stream = ProgramStream::new(Cursor::new(joined));
    for _ in 0..2 {
        let mut seen = Vec::new();
        while let Some(packet) = stream.next_packet().unwrap() {
            seen.push([packet.pts, packet.dts, packet.scr].map(|t| t.unwrap().0));
        }
        assert_eq!(
            seen,
            [
                [1010, 1005, 1000],
                [1010, 1005, 1000],
                [1510, 1505, 1500],
                [1510, 1505, 1500],
            ]
        );
        stream.rewind().unwrap();
    }
}

#[test]
fn only_a_pack_resumes_after_an_end_code() {
    const END: [u8; 4] = [0, 0, 1, 0xb9];
    let first = [pack(0), pes(0xe0, Some(10), None, b"a"), END.to_vec()].concat();
    let packet = pes(0xe0, Some(20), None, b"b");
    let mut broken = pack(0);
    broken[4] = 0x20;
    let tails: [&[u8]; 8] = [
        &[],
        &[0, 0, 1],
        &[0, 0, 1, 0xba],
        &[0, 0, 1, 0xba, 0x44, 0, 4, 0, 4, 1, 1, 0, 1],
        &[0, 0, 1, 0xbb, 0xff, 0xff, 1],
        &[0x55; 100],
        &packet,
        &broken,
    ];
    for tail in tails {
        let bytes = [first.as_slice(), tail].concat();
        assert_eq!(
            read(bytes.clone()),
            [Ok((Some(10), b"a".into()))],
            "{tail:?}"
        );
        let resumed = [bytes, pack(1), packet.clone()].concat();
        // Bytes that start a longer record can cover the pack that follows.
        if tail.len() != 3 && tail != [0, 0, 1, 0xba] {
            assert_eq!(read(resumed).len(), 2, "{tail:?}");
        }
    }
}

#[test]
fn rewinding_forgets_the_end_code() {
    let packet = pes(0xe0, Some(10), None, b"a");
    let bytes = [packet, vec![0, 0, 1, 0xb9]].concat();
    let mut stream = ProgramStream::new(Cursor::new(bytes));
    for _ in 0..2 {
        assert_eq!(stream.next_packet().unwrap().unwrap().data, b"a");
        assert!(stream.next_packet().unwrap().is_none());
        stream.rewind().unwrap();
    }
}

/// Fails once at its end, or every time.
struct Failing(Cursor<Vec<u8>>, Option<bool>);

impl Read for Failing {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self.0.read(out)? {
            0 if self.1 != Some(true) => {
                self.1 = self.1.map(|_| true);
                Err(io::ErrorKind::PermissionDenied.into())
            }
            count => Ok(count),
        }
    }
}

impl Seek for Failing {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

#[test]
fn a_failing_source_is_an_error_after_an_end_code_too() {
    for tail in [&[][..], &[0, 0, 1], &[0, 0, 1, 0xba, 0x21]] {
        let bytes = [pack(0), vec![0, 0, 1, 0xb9], tail.to_vec()].concat();
        for once in [None, Some(false)] {
            let mut stream = ProgramStream::new(Failing(Cursor::new(bytes.clone()), once));
            assert_eq!(
                stream.next_packet().unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
    }
}

#[test]
fn buffer_size_fields_use_both_values_of_their_scale_bit() {
    for scale in [0x40, 0x60, 0x5f, 0x7f] {
        let bytes = [0, 0, 1, 0xe0, 0, 4, scale, 1, 0x0f, 7];
        assert_eq!(read(bytes.to_vec()), [Ok((None, vec![7]))]);
    }
}

/// Ten packs 40 ms apart, each with one video packet, from a given clock.
fn part(clock: u64) -> Vec<u8> {
    let group = |index: u64| {
        let scr = (clock + index * 3600) % (1 << 33);
        [pack(scr), pes(0xe0, Some(scr + 900), None, b"v")].concat()
    };
    (0..10).flat_map(group).collect()
}

/// The time stamps of all packets in 40 ms from the first one.
fn places(bytes: &[u8]) -> Vec<Option<i64>> {
    let mut stream = ProgramStream::new(Cursor::new(bytes));
    let mut result = Vec::new();
    loop {
        match stream.next_packet() {
            Ok(Some(packet)) => result.push(packet.pts.map(|time| (time.0 - 900) / 3600)),
            Ok(None) => return result,
            Err(error) => assert_eq!(error.kind(), io::ErrorKind::InvalidData),
        }
    }
}

const PACK: usize = 12;
const END_CODE: [u8; 4] = [0, 0, 1, 0xb9];

#[test]
fn a_joined_part_continues_whatever_its_clock_is() {
    let expected: Vec<_> = (0..10).chain(9..19).map(Some).collect();
    for clock in [
        0,
        9 * 3600 - 1,
        90_000 * 60,
        90_000 * 36_000,
        1 << 32,
        (1 << 33) - 1000,
    ] {
        let bytes = [part(0), END_CODE.to_vec(), part(clock)].concat();
        assert_eq!(places(&bytes), expected, "{clock}");
    }
    // Both parts of one movie.
    let mut bytes = part(0);
    let middle = bytes.len() / 2;
    bytes.splice(middle..middle, END_CODE);
    assert_eq!(places(&bytes), (0..10).map(Some).collect::<Vec<_>>());
    let bytes = [part(0), END_CODE.to_vec(), part(36_000)].concat();
    assert_eq!(places(&bytes), (0..20).map(Some).collect::<Vec<_>>());
    // The second one goes on where the signed epoch or the clock starts over.
    for next in [1 << 32, 1 << 33] {
        let bytes = [part(next - 36_000), END_CODE.to_vec(), part(next)].concat();
        let found: Vec<_> = places(&bytes).into_iter().flatten().collect();
        assert_eq!(found.len(), 20);
        assert!(
            found.windows(2).all(|pair| pair[1] == pair[0] + 1),
            "{next}"
        );
    }
    // Three parts, each from zero.
    let bytes = [part(0), END_CODE.to_vec()].concat().repeat(3);
    let expected = (0..10).chain(9..19).chain(18..28).map(Some);
    assert_eq!(places(&bytes), expected.collect::<Vec<_>>());
}

#[test]
fn a_damaged_clock_beside_an_end_code_moves_nothing() {
    let damaged = |part: &mut Vec<u8>, index: usize, scr: u64| {
        let at = part.len() / 10 * index;
        part.splice(at..at + PACK, pack(scr));
    };
    for bit in 21..33 {
        // The last pack of a part: it ends one pack earlier.
        for next in [0, 36_000] {
            let mut first = part(0);
            damaged(&mut first, 9, (9 * 3600) ^ (1 << bit));
            let bytes = [first, END_CODE.to_vec(), part(next)].concat();
            let places = places(&bytes);
            assert_eq!(places[..9], (0..9).map(Some).collect::<Vec<_>>());
            assert!(places[9].is_none_or(|place| place == 9), "{bit}");
            let from = if next == 0 { 8 } else { 10 };
            let expected: Vec<_> = (from..from + 10).map(Some).collect();
            assert_eq!(places[10..], expected, "{bit}");
        }
        // The first pack of the next one, with two time stamps that agree.
        let mut second = part(0);
        damaged(&mut second, 0, 1 << bit);
        let at = second.len() / 10;
        second.splice(at..at, pes(0xe0, Some(950), None, b"v"));
        let bytes = [part(0), END_CODE.to_vec(), second].concat();
        let places = places(&bytes);
        assert_eq!(places[10..12], [None, None], "{bit}");
        let expected: Vec<_> = (9..18).map(Some).collect();
        assert_eq!(places[12..], expected, "{bit}");
    }
}

#[test]
fn a_joined_part_keeps_its_own_clock_from_its_second_pack_on() {
    let jump = 1_500;
    for (clocks, place) in [
        (&[0, 1, 2][..], 11),
        // The first two packs agree, so the third one is not another start.
        (&[0, 1, 1 + jump], 10 + jump),
    ] {
        let last = clocks.last().unwrap() * 3600;
        let mut bytes = [part(0), END_CODE.to_vec()].concat();
        bytes.extend(clocks.iter().flat_map(|clock| pack(clock * 3600)));
        bytes.extend(pes(0xe0, Some(last + 900), None, b"v"));
        assert_eq!(places(&bytes)[10..], [Some(place as i64)], "{clocks:?}");
    }
    // A time stamp beside the first clock is enough.
    let mut bytes = [part(0), END_CODE.to_vec()].concat();
    for clock in [0, jump] {
        bytes.extend(pack(clock * 3600));
        bytes.extend(pes(0xe0, Some(clock * 3600 + 900), None, b"v"));
    }
    assert_eq!(places(&bytes)[10..], [Some(9), Some(9 + jump as i64)]);
}

#[test]
fn a_part_without_a_usable_clock_is_not_continued() {
    let mut first = part(0);
    first.truncate(first.len() / 10);
    first.splice(..PACK, pack(1 << 31));
    let bytes = [first, END_CODE.to_vec(), part(3600)].concat();
    let expected: Vec<_> = [None].into_iter().chain((1..11).map(Some)).collect();
    assert_eq!(places(&bytes), expected);
    // An empty part between two others changes nothing.
    let empty = [pack(1 << 30), END_CODE.to_vec()].concat();
    let bytes = [part(0), END_CODE.to_vec(), empty, part(0)].concat();
    let expected: Vec<_> = (0..10).chain(9..19).map(Some).collect();
    assert_eq!(places(&bytes), expected);
}

#[test]
fn rewinding_forgets_clocks_and_far_time_stamps() {
    let far = [pack(0), pes(0xe0, Some(2_000_000), None, b"v")].concat();
    let joined = [part(0), END_CODE.to_vec(), part(0), END_CODE.to_vec()].concat();
    let led = [END_CODE.to_vec(), part(0)].concat();
    for bytes in [far, joined, led] {
        let mut stream = ProgramStream::new(Cursor::new(bytes));
        let mut seen = Vec::new();
        for _ in 0..3 {
            let pass: Vec<_> = std::iter::from_fn(|| stream.next_packet().unwrap())
                .map(|packet| packet.pts)
                .collect();
            seen.push(pass);
            stream.rewind().unwrap();
        }
        assert!(seen[1] == seen[0] && seen[2] == seen[0], "{seen:?}");
    }
}

#[test]
fn an_mpeg2_pack_after_an_end_code_is_unsupported() {
    let bytes = [&END_CODE[..], &[0, 0, 1, 0xba, 0x44, 0, 4, 0, 4, 1]].concat();
    assert_eq!(read(bytes), [Err(io::ErrorKind::Unsupported)]);
}
