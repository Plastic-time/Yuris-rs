use super::*;

fn wav(format: u16, channels: u16, bits: u16, data: &[u8]) -> Vec<u8> {
    let block = channels * bits / 8;
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(36u32 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&format.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&32003u32.to_le_bytes());
    out.extend_from_slice(&(32003u32 * u32::from(block)).to_le_bytes());
    out.extend_from_slice(&block.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() & 1 != 0 {
        out.push(0);
        let size = out.len() as u32 - 8;
        out[4..8].copy_from_slice(&size.to_le_bytes());
    }
    out
}

#[test]
fn pcm_wav_preserves_asymmetric_signed_samples_and_stereo_order() {
    let bytes = wav(1, 2, 16, &[0x35, 0x12, 0x98, 0xed, 0x03, 0x80, 0xfc, 0x7f]);
    let audio = decode_audio(&bytes).unwrap();
    let stream = &audio.streams[0];
    assert_eq!(
        (stream.sample_rate, stream.channels, stream.frames()),
        (32003, 2, 2)
    );
    assert_eq!(stream.samples, [0x1235, -4712, -32765, 32764]);
    assert_eq!(stream.bits_per_sample, 16);
    assert_eq!(probe_audio(&bytes).unwrap()[0].bits_per_sample, 16);
    assert_eq!(probe_audio(&bytes).unwrap()[0].frames, 2);
}

#[test]
fn pcm_wav_unsigned_eight_bit_and_signed_twenty_four_bit() {
    assert_eq!(
        probe_audio(&wav(1, 1, 8, &[0, 3, 129, 255])).unwrap()[0].bits_per_sample,
        8
    );
    assert_eq!(
        decode_audio(&wav(1, 1, 8, &[0, 3, 129, 255]))
            .unwrap()
            .streams[0]
            .samples,
        [-32768, -32000, 256, 32512]
    );
    assert_eq!(
        decode_audio(&wav(1, 1, 24, &[0x7f, 0x23, 0x01, 0x81, 0xdc, 0xfe]))
            .unwrap()
            .streams[0]
            .samples,
        [0x0123, -292]
    );
}

#[test]
fn wav_reading_stops_once_the_format_and_data_are_found() {
    let samples = |bytes: &[u8]| {
        let pcm = decode_audio(bytes).unwrap().streams.remove(0);
        assert_eq!(probe_audio(bytes).unwrap()[0].frames, pcm.frames());
        pcm.samples
    };
    let original = wav(1, 1, 16, &[0x35, 0x12]);
    let mut size = original.clone();
    size[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut rate = original.clone();
    rate[28..32].fill(0);
    let mut lists = vec![size, rate];
    let second = wav(1, 1, 16, &[0x77, 0x77]);
    for tail in [
        &b"LI"[..],
        b"LIST\xff\xff\xff\xffx",
        &second[12..36],
        &second[36..],
    ] {
        let mut bytes = original.clone();
        bytes.extend_from_slice(tail);
        let size = bytes.len() as u32 - 8;
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        lists.push(bytes);
    }
    for bytes in &lists {
        assert_eq!(samples(bytes), [0x1235]);
    }
    // Only the first format and data chunks count, in either order, and data
    // ending inside a frame plays its whole frames.
    let mut swapped = original[..12].to_vec();
    swapped.extend_from_slice(&original[36..]);
    swapped.extend_from_slice(&second[36..]);
    swapped.extend_from_slice(&original[12..36]);
    let size = swapped.len() as u32 - 8;
    swapped[4..8].copy_from_slice(&size.to_le_bytes());
    assert_eq!(samples(&swapped), [0x1235]);
    assert_eq!(samples(&wav(1, 2, 16, &[1, 0, 2, 0, 3])), [1, 2]);
    // Chunks past the RIFF length are not part of the file.
    let mut outside = original.clone();
    outside[4..8].copy_from_slice(&28u32.to_le_bytes());
    assert!(decode_audio(&outside).is_err());
}

#[test]
fn wav_rejects_truncated_chunks_and_zero_channels() {
    let mut bytes = wav(1, 1, 16, &[0x35, 0x12]);
    bytes.pop();
    assert!(decode_audio(&bytes).is_err());
    assert!(decode_audio(&wav(1, 0, 16, &[])).is_err());
    assert!(decode_audio(&wav(0xffff, 1, 16, &[1, 2])).is_err());
}

#[test]
fn wav_metadata_chunks_and_padding_are_validated() {
    let original = wav(1, 1, 16, &[0x35, 0x12]);
    for (offset, value) in [(8, b'X'), (12, b'X'), (36, b'X'), (32, 3), (34, 7)] {
        let mut bytes = original.clone();
        bytes[offset] = value;
        assert!(decode_audio(&bytes).is_err(), "offset {offset}");
    }
    let mut invalid_size = original.clone();
    invalid_size[4..8].copy_from_slice(&3u32.to_le_bytes());
    assert!(decode_audio(&invalid_size).is_err());
    // An odd data chunk at the end of the file may lack its padding.
    let mut padded = wav(1, 1, 8, &[131]);
    padded.pop();
    let size = padded.len() as u32 - 8;
    padded[4..8].copy_from_slice(&size.to_le_bytes());
    assert_eq!(
        decode_audio(&padded).unwrap().streams[0].samples,
        [(131 - 128) << 8]
    );
}

#[test]
fn wav_wrong_block_alignment_is_rejected_with_other_fields_consistent() {
    let mut bytes = wav(1, 1, 16, &[0x35, 0x12, 0x98, 0xed, 0x13, 0x37]);
    // Six bytes divide by both the invalid stored block and the true width.
    // The byte rate already matches the true mono i16 format.
    bytes[32..34].copy_from_slice(&3u16.to_le_bytes());
    assert!(decode_audio(&bytes).is_err());
    assert!(probe_audio(&bytes).is_err());
}

#[test]
fn wav_zero_rate_is_rejected_even_with_a_matching_zero_byte_rate() {
    let mut bytes = wav(1, 1, 16, &[0x35, 0x12]);
    bytes[24..32].fill(0);
    assert!(decode_audio(&bytes).is_err());
    assert!(probe_audio(&bytes).is_err());
}

#[test]
fn wav_wide_integer_float_and_extensible_formats_have_explicit_sample_rules() {
    assert_eq!(
        decode_audio(&wav(1, 1, 32, &[0x51, 0x73, 0x35, 0x12]))
            .unwrap()
            .streams[0]
            .samples,
        [0x1235]
    );
    for bits in [32, 64] {
        let values = [-1.0_f64, 0.25, -0.5, 1.0];
        let bytes = values
            .into_iter()
            .flat_map(|value| {
                if bits == 32 {
                    (value as f32).to_le_bytes().to_vec()
                } else {
                    value.to_le_bytes().to_vec()
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(
            decode_audio(&wav(3, 1, bits, &bytes)).unwrap().streams[0].samples,
            [-32768, 8192, -16384, 32767]
        );
    }
    assert!(decode_audio(&wav(3, 1, 32, &f32::NAN.to_le_bytes())).is_err());
    assert!(decode_audio(&wav(3, 1, 64, &f64::INFINITY.to_le_bytes())).is_err());
    let source = wav(1, 1, 24, &[0x7f, 0x23, 0x01]);
    let mut extensible = source[..36].to_vec();
    extensible[16..20].copy_from_slice(&40u32.to_le_bytes());
    extensible[20..22].copy_from_slice(&0xfffeu16.to_le_bytes());
    extensible.extend_from_slice(&22u16.to_le_bytes());
    extensible.extend_from_slice(&24u16.to_le_bytes());
    extensible.extend_from_slice(&1u32.to_le_bytes());
    extensible.extend_from_slice(&[
        1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
    ]);
    extensible.extend_from_slice(&source[36..]);
    let size = extensible.len() as u32 - 8;
    extensible[4..8].copy_from_slice(&size.to_le_bytes());
    assert_eq!(
        decode_audio(&extensible).unwrap().streams[0].samples,
        [0x0123]
    );
    for (offset, value) in [(36, 21), (38, 0), (38, 25), (46, 1)] {
        let mut invalid = extensible.clone();
        invalid[offset] = value;
        assert!(
            decode_audio(&invalid).is_err(),
            "extensible offset {offset}"
        );
    }
}

#[test]
fn pcm_rounding_saturates_and_rounds_half_to_even() {
    assert_eq!(
        [
            -2.0,
            -1.0,
            -1.5 / 32768.0,
            -0.5 / 32768.0,
            0.5 / 32768.0,
            1.5 / 32768.0,
            1.0,
            2.0
        ]
        .map(quantize),
        [-32768, -32768, -2, 0, 0, 2, 32767, 32767]
    );
}

#[derive(Default)]
pub(super) struct BitWriter {
    pub(super) bytes: Vec<u8>,
    count: usize,
}

impl BitWriter {
    pub fn put(&mut self, value: u32, count: u32) {
        for bit in 0..count {
            if self.count.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let last = self.bytes.len() - 1;
            self.bytes[last] |= ((value >> bit & 1) as u8) << (self.count % 8);
            self.count += 1;
        }
    }
}

fn identification(channels: u8, rate: u32) -> Vec<u8> {
    let mut packet = b"\x01vorbis".to_vec();
    packet.extend_from_slice(&0u32.to_le_bytes());
    packet.push(channels);
    packet.extend_from_slice(&rate.to_le_bytes());
    packet.extend_from_slice(&[0; 12]);
    packet.extend_from_slice(&[0x76, 1]);
    packet
}

fn setup_silence() -> Vec<u8> {
    setup_with(&[])
}

fn setup_with(changes: &[(&str, u32)]) -> Vec<u8> {
    let mut b = BitWriter::default();
    let mut put = |name: &str, value, width| {
        b.put(
            changes
                .iter()
                .find(|(field, _)| *field == name)
                .map_or(value, |(_, replacement)| *replacement),
            width,
        );
    };
    put("book.count", 0, 8); // One scalar codebook.
    put("book.sync", 0x564342, 24);
    put("book.dimensions", 1, 16);
    put("book.entries", 1, 24);
    put("book.ordered", 0, 1);
    put("book.sparse", 0, 1);
    put("book.length", 0, 5);
    put("book.lookup", 0, 4);
    put("time.count", 0, 6);
    put("time.type", 0, 16);
    put("floor.count", 0, 6);
    put("floor.type", 1, 16);
    put("floor.partitions", 0, 5);
    put("floor.multiplier", 0, 2);
    put("floor.range", 6, 4);
    put("residue.count", 0, 6);
    put("residue.type", 2, 16);
    put("residue.begin", 0, 24);
    put("residue.end", 0, 24);
    put("residue.partition", 0, 24);
    put("residue.classes", 0, 6);
    put("residue.classbook", 0, 8);
    put("residue.cascade.low", 0, 3);
    put("residue.cascade.high.flag", 0, 1);
    put("mapping.count", 0, 6);
    put("mapping.type", 0, 16);
    put("mapping.submaps.flag", 0, 1);
    put("mapping.coupling.flag", 0, 1);
    put("mapping.reserved", 0, 2);
    put("mapping.time", 0, 8);
    put("mapping.floor", 0, 8);
    put("mapping.residue", 0, 8);
    put("mode.count", 1, 6);
    for long in [0, 1] {
        put("mode.long", long, 1);
        put("mode.window", 0, 16);
        put("mode.transform", 0, 16);
        put("mode.mapping", 0, 8);
    }
    put("setup.framing", 1, 1);
    let mut packet = b"\x05vorbis".to_vec();
    packet.extend_from_slice(&b.bytes);
    packet
}

pub(super) fn page(
    serial: u32,
    sequence: u32,
    flags: u8,
    granule: u64,
    laces: &[u8],
    body: &[u8],
) -> Vec<u8> {
    let mut out = b"OggS\0".to_vec();
    out.push(flags);
    out.extend_from_slice(&granule.to_le_bytes());
    out.extend_from_slice(&serial.to_le_bytes());
    out.extend_from_slice(&sequence.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.push(laces.len() as u8);
    out.extend_from_slice(laces);
    out.extend_from_slice(body);
    let mut crc = 0u32;
    for &byte in &out {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            let top = crc & (1 << 31) != 0;
            crc <<= 1;
            if top {
                crc ^= 0x04c1_1db7;
            }
        }
    }
    out[22..26].copy_from_slice(&crc.to_le_bytes());
    out
}

pub(super) fn silent_ogg(serial: u32, channels: u8, rate: u32) -> Vec<u8> {
    silent_ogg_with_setup(serial, channels, rate, setup_silence())
}

fn silent_ogg_with_setup(serial: u32, channels: u8, rate: u32, mut setup: Vec<u8>) -> Vec<u8> {
    let id = identification(channels, rate);
    let mut comment = b"\x03vorbis".to_vec();
    comment.extend_from_slice(&0u32.to_le_bytes());
    comment.extend_from_slice(&1u32.to_le_bytes());
    comment.extend_from_slice(&12u32.to_le_bytes());
    comment.extend_from_slice(b"LOOPSTART=13");
    comment.push(1);
    setup.resize(300, 0); // Header padding forces a page continuation.
    let mut out = page(serial, 0, 2, 0, &[id.len() as u8], &id);
    let mut body = comment.clone();
    body.extend_from_slice(&setup[..255]);
    out.extend_from_slice(&page(serial, 1, 0, 0, &[comment.len() as u8, 255], &body));
    out.extend_from_slice(&page(serial, 2, 1, 0, &[45], &setup[255..]));
    // Short -> long with short neighbors -> short: 48 + 48 frames, clipped to 91.
    let packets = [0u8, 2, 0];
    out.extend_from_slice(&page(serial, 3, 4, 91, &[1, 1, 1], &packets));
    out
}

#[test]
fn vorbis_rejects_invalid_identification_fields_before_setup() {
    let original = silent_ogg(13, 2, 32003);
    for (offset, value) in [
        (0, 3),
        (1, b'X'),
        (7, 1),
        (11, 0),
        (28, 0x75),
        (28, 0xe6),
        (28, 0x67),
        (29, 0),
    ] {
        let mut id = identification(2, 32003);
        id[offset] = value;
        let mut bytes = page(13, 0, 2, 0, &[id.len() as u8], &id);
        bytes.extend_from_slice(&original[58..]);
        assert!(
            decode_audio(&bytes).is_err(),
            "offset={offset}, value={value}"
        );
    }
    let mut id = identification(2, 0);
    let mut bytes = page(13, 0, 2, 0, &[id.len() as u8], &id);
    bytes.extend_from_slice(&original[58..]);
    assert!(decode_audio(&bytes).is_err());
    id.truncate(29);
    let mut bytes = page(13, 0, 2, 0, &[id.len() as u8], &id);
    bytes.extend_from_slice(&original[58..]);
    assert!(decode_audio(&bytes).is_err());
}

#[test]
fn vorbis_rejects_reserved_setup_types_and_invalid_indices() {
    assert!(decode_audio(&silent_ogg_with_setup(13, 2, 32003, setup_with(&[]))).is_ok());
    for (name, value) in [
        ("book.sync", 0),
        ("book.dimensions", 0),
        ("book.entries", 0),
        ("book.entries", 0x00ff_ffff),
        ("book.length", 1),
        ("book.lookup", 3),
        ("time.type", 1),
        ("floor.type", 2),
        ("residue.type", 3),
        ("residue.begin", 1),
        ("residue.classbook", 1),
        ("residue.classes", 1),
        ("mapping.type", 1),
        ("mapping.reserved", 1),
        ("mapping.floor", 1),
        ("mapping.residue", 1),
        ("mode.window", 1),
        ("mode.transform", 1),
        ("mode.mapping", 1),
        ("setup.framing", 0),
    ] {
        let bytes = silent_ogg_with_setup(13, 2, 32003, setup_with(&[(name, value)]));
        assert!(decode_audio(&bytes).is_err(), "{name}={value}");
        assert!(probe_audio(&bytes).is_err(), "probe {name}={value}");
    }
}

#[test]
fn vorbis_continued_setup_short_long_overlap_and_final_granule() {
    let bytes = silent_ogg(0x1357_2468, 2, 32003);
    let pcm = decode_audio(&bytes).unwrap();
    assert_eq!(pcm.streams.len(), 1);
    assert_eq!(pcm.streams[0].frames(), 91);
    assert_eq!(pcm.streams[0].channels, 2);
    assert_eq!(pcm.streams[0].sample_rate, 32003);
    assert_eq!(pcm.streams[0].comments, [b"LOOPSTART=13".to_vec()]);
    assert_eq!(pcm.streams[0].samples, vec![0; 182]);
    assert_eq!(probe_audio(&bytes).unwrap()[0].frames, 91);
}

#[test]
fn vorbis_complete_physical_eof_without_eos_keeps_all_completed_frames() {
    let mut bytes = silent_ogg(13, 2, 32003);
    bytes.truncate(bytes.len() - 33);
    bytes.extend_from_slice(&page(13, 3, 0, 48, &[1, 1], &[0, 2]));
    bytes.extend_from_slice(&page(13, 4, 0, 96, &[1], &[0]));
    let infos = probe_audio(&bytes).unwrap();
    assert_eq!(infos.len(), 1);
    assert_eq!(infos[0].frames, 96);
    let audio = decode_audio(&bytes).unwrap();
    assert_eq!(audio.streams.len(), 1);
    assert_eq!(audio.streams[0].frames(), 96);
    assert_eq!(audio.streams[0].samples, vec![0; 192]);

    // A truncated last page is never read, so the stream ends before it.
    let short = &bytes[..bytes.len() - 1];
    assert_eq!(probe_audio(short).unwrap()[0].frames, 48);
    assert_eq!(decode_audio(short).unwrap().streams[0].frames(), 48);
    let mut partial_page = page(13, 5, 0, u64::MAX, &[255], &[0; 255]);
    partial_page.pop();
    bytes.extend_from_slice(&partial_page);
    assert_eq!(probe_audio(&bytes).unwrap()[0].frames, 96);
    assert_eq!(decode_audio(&bytes).unwrap().streams[0].frames(), 96);
}

#[test]
fn vorbis_physical_eof_discards_only_the_unfinished_packet_tail() {
    let mut prefix = silent_ogg(13, 2, 32003);
    prefix.truncate(prefix.len() - 33);
    let mut body = vec![0, 2, 0];
    body.extend_from_slice(&[0x06; 255]);
    let mut bytes = prefix.clone();
    bytes.extend_from_slice(&page(13, 3, 0, 96, &[1, 1, 1, 255], &body));
    assert_eq!(probe_audio(&bytes).unwrap()[0].frames, 96);
    let audio = decode_audio(&bytes).unwrap();
    assert_eq!(audio.streams[0].frames(), 96);
    assert_eq!(audio.streams[0].samples, vec![0; 192]);

    assert!(decode_audio(&bytes[..bytes.len() - 1]).is_err());
    let mut eos = prefix.clone();
    eos.extend_from_slice(&page(13, 3, 4, 96, &[1, 1, 1, 255], &body));
    assert_eq!(decode_audio(&eos).unwrap().streams[0].frames(), 96);
    // Nothing of an ended stream's tail reaches the next stream.
    eos.extend_from_slice(&silent_ogg(29, 1, 22051));
    assert_eq!(decode_audio(&eos).unwrap().streams[1].frames(), 91);
    let mut no_granule = prefix.clone();
    no_granule.extend_from_slice(&page(13, 3, 0, u64::MAX, &[1, 1, 1, 255], &body));
    assert_eq!(decode_audio(&no_granule).unwrap().streams[0].frames(), 96);
    let mut inconsistent = bytes.clone();
    inconsistent.extend_from_slice(&page(13, 4, 0, 128, &[1], &[0]));
    assert!(decode_audio(&inconsistent).is_err());
    let corrupt = bytes.len() - 2;
    bytes[corrupt] ^= 1;
    assert!(decode_audio(&bytes).is_err());
}

#[test]
fn valid_compact_silence_packets_are_not_rejected_by_descriptor_expansion() {
    let mut bytes = silent_ogg(13, 2, 32003);
    bytes.truncate(bytes.len() - 33);
    let packet_count = 200;
    let frames = (packet_count - 1) * 32; // Short block 64: no output from the first block.
    bytes.extend_from_slice(&page(
        13,
        3,
        4,
        frames as u64,
        &vec![1; packet_count],
        &vec![0; packet_count],
    ));
    assert_eq!(probe_audio(&bytes).unwrap()[0].frames, frames as u64);
    let audio = decode_audio(&bytes).unwrap();
    assert_eq!(audio.streams[0].frames(), frames as u64);
    assert_eq!(audio.streams[0].samples, vec![0; frames * 2]);
}

#[test]
fn vorbis_chains_preserve_each_stream_format_and_comment() {
    let mut bytes = silent_ogg(13, 2, 32003);
    bytes.extend_from_slice(&silent_ogg(29, 1, 22051));
    let audio = decode_audio(&bytes).unwrap();
    assert_eq!(audio.streams.len(), 2);
    assert_eq!(
        (
            audio.streams[1].sample_rate,
            audio.streams[1].channels,
            audio.streams[1].frames()
        ),
        (22051, 1, 91)
    );
    let infos = probe_audio(&bytes).unwrap();
    assert_eq!(infos.len(), 2);
    assert_eq!(infos[1].frames, 91);
}

#[test]
fn bytes_outside_ogg_pages_are_skipped() {
    let bytes = silent_ogg(13, 2, 32003);
    let frames = |bytes: &[u8]| {
        let frames = decode_audio(bytes).unwrap().streams[0].frames();
        assert_eq!(probe_audio(bytes).unwrap()[0].frames, frames as u64);
        frames
    };
    let second = 27 + 1 + 30;
    assert_eq!(&bytes[second..second + 4], b"OggS");
    let mut fake = page(13, 1, 0, 0, &[9], &[0; 9]);
    fake[22] ^= 1;
    for garbage in [&b"junk"[..], &fake] {
        for at in [0, second, bytes.len()] {
            let mut bytes = bytes.clone();
            bytes.splice(at..at, garbage.iter().copied());
            // The file itself must still start with a page's mark.
            if at == 0 && garbage == b"junk" {
                assert!(decode_audio(&bytes).is_err());
            } else {
                assert_eq!(frames(&bytes), 91);
            }
        }
    }
    // An end page without a packet ends the stream without trimming it.
    let mut empty_end = bytes[..bytes.len() - 33].to_vec();
    empty_end.extend_from_slice(&page(13, 3, 0, 96, &[1, 1, 1], &[0, 2, 0]));
    empty_end.extend_from_slice(&page(13, 4, 4, 91, &[], &[]));
    assert_eq!(frames(&empty_end), 96);
}

#[test]
fn many_damaged_ogg_pages_are_an_error_instead_of_quadratic_work() {
    let mut bytes = silent_ogg(13, 2, 32003);
    let mut header = [0; 27];
    header[..4].copy_from_slice(b"OggS");
    header[26] = 255;
    // Overlapping headers that each claim a page of several thousand bytes.
    for _ in 0..40_000 {
        bytes.extend_from_slice(&header);
    }
    bytes.extend_from_slice(&[255; 70_000]);
    assert_eq!(
        decode_audio(&bytes).unwrap_err(),
        "too many damaged Ogg pages"
    );
}

#[test]
fn ogg_corruption_and_incomplete_pages_return_errors() {
    let mut bytes = silent_ogg(13, 2, 32003);
    bytes[28] ^= 7;
    assert!(decode_audio(&bytes).is_err());
    let bytes = silent_ogg(13, 2, 32003);
    for size in [0, 3, 26, 27, 58, bytes.len() - 1] {
        assert!(decode_audio(&bytes[..size]).is_err());
    }
}

#[test]
fn malformed_audio_never_panics_or_allocates_from_unframed_counts() {
    let seeds = [
        wav(1, 2, 16, &[0x35, 0x12, 0x98, 0xed]),
        silent_ogg(13, 2, 32003),
    ];
    for seed in seeds {
        for length in 0..seed.len() {
            assert!(std::panic::catch_unwind(|| decode_audio(&seed[..length])).is_ok());
        }
        let mut random = 0x1357_2468u32;
        for _ in 0..2048 {
            let mut bytes = seed.clone();
            for _ in 0..3 {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                let index = random as usize % bytes.len();
                bytes[index] ^= (random >> 24) as u8 | 1;
            }
            assert!(std::panic::catch_unwind(|| decode_audio(&bytes)).is_ok());
            assert!(std::panic::catch_unwind(|| probe_audio(&bytes)).is_ok());
        }
    }
}
