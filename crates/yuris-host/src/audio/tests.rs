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
    assert_eq!(samples(&wav(1, 2, 16, &[1, 0, 2, 0, 3, 0, 9])), [1, 2]);
    let mut formats = original[..36].to_vec();
    formats.extend_from_slice(&wav(1, 1, 8, &[])[12..36]);
    formats.extend_from_slice(&original[36..]);
    let size = formats.len() as u32 - 8;
    formats[4..8].copy_from_slice(&size.to_le_bytes());
    assert_eq!(samples(&formats), [0x1235]);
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
    if changes.contains(&("mapping.submaps.flag", 1)) {
        put("mapping.submaps.count", 1, 4);
    }
    put("mapping.coupling.flag", 0, 1);
    let has = |name| changes.contains(&(name, 1));
    if has("mapping.coupling.flag") {
        put("mapping.coupling.count", 0, 8);
        let width = if has("four.channels") { 2 } else { 1 };
        put("mapping.magnitude", 0, width);
        put("mapping.angle", 1, width);
    }
    put("mapping.reserved", 0, 2);
    if has("mapping.submaps.flag") {
        for _ in 0..if has("four.channels") { 4 } else { 2 } {
            put("mapping.mux", 1, 4);
        }
    }
    for _ in 0..if has("mapping.submaps.flag") { 2 } else { 1 } {
        put("mapping.time", 0, 8);
        put("mapping.floor", 0, 8);
        put("mapping.residue", 0, 8);
    }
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

/// A three-channel setup with two submaps, two coupling steps, two floors and
/// two residues, so that every stage of a packet changes the output.
fn busy_setup() -> Vec<u8> {
    let mut b = BitWriter::default();
    let mut put = |value: u32, width| b.put(value, width);
    let book = |put: &mut dyn FnMut(u32, u32), dimensions, bits: u32| {
        put(0x564342, 24);
        put(dimensions, 16);
        put(1 << bits, 24);
        put(1, 1); // Ordered: every word has the same length.
        put(bits - 1, 5);
        put(1 << bits, bits + 1);
    };
    put(4, 8);
    book(&mut put, 2, 2); // Book 0: two residue classes of two partitions.
    put(0, 4);
    book(&mut put, 2, 4); // Book 1: a lattice of -4.5 to 4.5.
    put(1, 4);
    put(0x8000_0000 | (781 << 21) | 9, 32);
    put((782 << 21) | 3, 32);
    put(1, 4);
    put(0, 1);
    for value in [0, 1, 2, 3] {
        put(value, 2);
    }
    book(&mut put, 4, 2); // Book 2: explicit vectors of -7 to 8.
    put(2, 4);
    put(0x8000_0000 | (782 << 21) | 7, 32);
    put((782 << 21) | 1, 32);
    put(3, 4);
    put(0, 1);
    for value in [3, 11, 6, 0, 15, 8, 2, 13, 7, 1, 14, 5, 10, 4, 12, 9] {
        put(value, 4);
    }
    book(&mut put, 1, 2); // Book 3: floor subclasses.
    put(0, 4);
    book(&mut put, 1, 6); // Book 4: floor corrections.
    put(0, 4);
    put(0, 6);
    put(0, 16);
    put(1, 6); // Two floors.
    put(1, 16);
    put(2, 5);
    put(0, 4);
    put(1, 4);
    put(2, 3); // Class 0: three points, with one subclass left empty.
    put(1, 2);
    put(3, 8);
    put(5, 8);
    put(0, 8);
    put(1, 3); // Class 1: two points.
    put(0, 2);
    put(5, 8);
    put(3, 2); // Range 64.
    put(5, 4); // The long block reaches past the last point.
    for x in [9, 24, 3, 17, 28] {
        put(x, 5);
    }
    put(1, 16);
    put(1, 5);
    put(0, 4);
    put(1, 3);
    put(0, 2);
    put(5, 8);
    put(1, 2); // Range 128.
    put(6, 4);
    put(40, 6);
    put(10, 6);
    put(1, 6); // Two residues, interleaved and separate.
    for (kind, begin, end) in [(2, 4, 100), (1, 0, 64)] {
        put(kind, 16);
        put(begin, 24);
        put(end, 24);
        put(7, 24);
        put(1, 6);
        put(0, 8);
        put(1, 3); // Class 0: stage 0.
        put(0, 1);
        put(4, 3); // Class 1: stages 2 and 3.
        put(1, 1);
        put(1, 5);
        for book in [1, 2, 1] {
            put(book, 8);
        }
    }
    put(0, 6);
    put(0, 16);
    put(1, 1);
    put(1, 4); // Two submaps.
    put(1, 1);
    put(1, 8); // Two coupling steps that share channel 1.
    for channel in [0, 1, 2, 1] {
        put(channel, 2);
    }
    put(0, 2);
    for submap in [0, 1, 0] {
        put(submap, 4);
    }
    for index in [0, 1] {
        put(0, 8);
        put(index, 8);
        put(index, 8);
    }
    put(1, 6);
    for long in [0, 1] {
        put(long, 1);
        put(0, 16);
        put(0, 16);
        put(0, 8);
    }
    put(1, 1);
    let mut packet = b"\x05vorbis".to_vec();
    packet.extend_from_slice(&b.bytes);
    packet
}

/// Random bits are valid audio, so packets only fix their type, block size
/// and window flags.
fn busy_ogg(seed: u32, heads: [u8; 6]) -> Vec<u8> {
    let mut random = seed;
    let mut sizes = [96, 160, 160, 23, 96, 96].into_iter();
    let packets = heads.map(|head| {
        let size = sizes.next().unwrap();
        let mut packet = (0..size)
            .map(|_| {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                (random >> 11) as u8
            })
            .collect::<Vec<_>>();
        let mask = if head & 2 == 0 { 3 } else { 15 };
        packet[0] = packet[0] & !mask | head;
        packet
    });
    let mut comment = b"\x03vorbis".to_vec();
    comment.extend_from_slice(&[0; 8]);
    comment.push(1);
    let setup = busy_setup();
    let id = identification(3, 32003);
    let mut out = page(13, 0, 2, 0, &[id.len() as u8], &id);
    let mut laces = vec![comment.len() as u8, setup.len() as u8];
    let mut body = comment;
    body.extend_from_slice(&setup);
    out.extend_from_slice(&page(13, 1, 0, 0, &laces, &body));
    laces = packets.iter().map(|packet| packet.len() as u8).collect();
    let frames = 48 + 64 + 64 + 48 + 32;
    out.extend_from_slice(&page(13, 2, 4, frames, &laces, &packets.concat()));
    out
}

#[test]
fn a_packet_with_every_stage_decodes_to_the_original_samples() {
    // Played by 555 `0x48761e`, emulated alone on this synthetic stream.
    const EXPECTED: [i16; 768] = [
        -1, 289, 0, 6, 157, -7, 21, 38, -16, 50, -64, 14, 94, -73, 73, 142, 13, 63, 213, 92, -67,
        311, 84, -188, 366, 45, -119, 376, 9, 115, 461, -41, 258, 515, -78, 144, 387, -71, -93,
        293, -69, -202, 301, -112, -138, 152, -176, -38, -165, -163, 41, -378, -88, 174, -436, -47,
        299, -674, -41, 161, -1067, -38, -298, -1151, -16, -643, -1140, 3, -349, -1393, 12, 450,
        -1505, 17, 913, -1363, 14, 429, -1274, 1, -564, -1226, -6, -969, -1098, -3, -304, -869, 1,
        683, -619, 1, 856, -348, 0, 33, -114, 0, -793, 39, 0, -645, 465, 0, 273, 787, 0, 834, 644,
        0, 364, 996, 0, -545, 1479, 0, -771, 1155, 0, -32, 1135, 0, 774, 1561, 0, 656, 1318, 0,
        -266, 994, 0, -917, 1118, 0, -540, 948, 0, 419, 563, 0, 865, 474, 0, 335, 230, 0, -509,
        -117, 0, -699, -91, 1, -75, -356, 1, 599, -774, 1, 569, -591, 2, -72, -648, 3, -576, -1065,
        3, -442, -952, 3, 86, -711, 3, 401, -883, 3, 260, -1060, 3, -44, -731, 3, -143, -448, 4,
        -39, -711, 3, 11, -570, 4, -91, -147, 5, -152, -221, 5, -1, -167, 7, 224, 22, 10, 232, 130,
        9, -26, 274, 2, -268, 94, -3, -214, 211, -3, 67, 554, -1, 248, 212, -3, 144, 166, -4, -91,
        529, -9, -189, 274, -6, -86, 199, 3, 50, 436, 0, 75, 220, -1, 31, 211, 1, 30, 386, 0, 67,
        163, -4, 41, 211, 7, -66, 379, 13, -133, 117, 5, -59, 137, 5, 86, 313, 2, 136, 110, 5, 34,
        40, 7, -99, 105, -5, -113, 34, -23, -10, -9, -28, 80, -66, -23, 70, -68, -18, 0, -33, -20,
        -38, -113, -17, -20, -118, -16, 2, -54, -21, -7, -87, -21, -21, -119, -24, -5, -90, -28,
        27, -71, -34, 34, -84, -45, 6, -81, -55, -23, -49, -66, -23, -32, -76, -2, -19, -78, 11, 4,
        -79, 7, 18, -86, 0, 25, -97, -1, 26, -96, 0, 20, -99, 0, 9, -123, 0, -3, -133, -1, -15,
        -145, -2, -24, -149, -2, -26, -141, -1, -21, -137, 1, -11, -127, 5, 1, -109, 9, 10, -98,
        13, 14, -85, 14, 15, -78, 11, 15, -80, 4, 17, -75, -6, 18, -58, -16, 13, -45, -25, -1, -43,
        -29, -20, -48, -27, -36, -50, -18, -39, -49, -4, -23, -53, 13, 4, -66, 28, 28, -70, 38, 35,
        -65, 39, 21, -68, 30, -2, -83, 14, -17, -97, -7, -13, -112, -27, 6, -115, -40, 25, -110,
        -43, 26, -104, -33, 2, -111, -12, -32, -107, 13, -53, -93, 37, -43, -91, 52, -5, -88, 53,
        39, -80, 39, 60, -64, 11, 44, -48, -23, 2, -35, -55, -39, -32, -77, -51, -34, -82, -26,
        -29, -68, 18, -20, -34, 48, -15, 11, 43, -16, 58, 5, -15, 97, -40, -11, 118, -60, -8, 115,
        -40, -10, 85, 8, -14, 35, 52, -14, -27, 63, -10, -87, 32, -7, -132, -19, -8, -152, -57, -8,
        -140, -55, -6, -98, -17, -3, -34, 32, -4, 40, 58, -6, 108, 45, -4, 156, 2, 0, 173, -42, 3,
        154, -57, 1, 103, -33, -2, 30, 13, -2, -51, 48, 0, -123, 50, 2, -172, 18, 0, -186, -25, -2,
        -162, -50, 0, -104, -40, 2, -24, -4, 2, 62, 34, 0, 138, 47, -1, 186, 27, 0, 197, -10, 1,
        168, -40, 0, 103, -40, -1, 16, -13, 0, -75, 22, 1, -153, 41, 0, -200, 30, -2, -207, -1, -2,
        -174, -31, 1, -97, -38, 2, -22, -18, 1, 80, 14, -1, 130, 35, -2, 206, 30, 1, 195, 4, 2,
        177, -23, 1, 107, -32, -1, -16, -18, -2, -92, 7, -1, -243, 24, 1, -146, 23, 1, -157, 6, 0,
        32, -12, -1, -32, -18, -1, 33, -11, 1, 2, 2, 1, 22, 10, 0, 88, 9, 0, 43, 3, 0, 184, -3, 0,
        50, -4, 0, 132, -2, 0, -40, 0, 0, 57, 1, 0, -13, 0, 0, 32, 0, 0, 36, -1, 0, 19, 5, 0, 77,
        -6, 0, -14, -9, 0, 52, 46, 0, -65, -93, 0, -3, 132, 0, 1, -148, 0, 86, 136, 0, 95, -93, 0,
        -69, 32, 0, -175, 44, 1, -217, -124, -1, -53, 223, 1, 125, -333, 0, 268, 430, 0, 78, -465,
        0, -155, 421, 1, -402, -330, -1, -331, 216, 2, 73, -91, -2, 302, -79, 1, 422, 284, 0, 103,
        -516, 1, -324, 715, 0, -431, -849, -1, -323, 829, 1, 155, -607, 0, 498, 197, -1, 415, 266,
        0, 52, -618, 1, -424, 761, -1, -554,
    ];
    // The second set's window flags disagree with the neighboring blocks.
    for heads in [[0, 10, 14, 6, 0, 0], [0, 6, 2, 14, 0, 0]] {
        let bytes = busy_ogg(3, heads);
        let pcm = decode_audio(&bytes).unwrap().streams.remove(0);
        assert_eq!((pcm.channels, pcm.sample_rate), (3, 32003));
        assert_eq!(pcm.samples, EXPECTED);
    }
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
fn vorbis_coupling_and_submap_indices_are_checked_at_their_widths() {
    let coupled = ("mapping.coupling.flag", 1);
    let submaps = ("mapping.submaps.flag", 1);
    let four = ("four.channels", 1);
    for (channels, changes, valid) in [
        (2, vec![coupled], true),
        (2, vec![coupled, ("mapping.magnitude", 1)], false),
        (2, vec![coupled, ("mapping.angle", 0)], false),
        (2, vec![submaps], true),
        (2, vec![submaps, ("mapping.mux", 2)], false),
        (4, vec![coupled, four], true),
        (4, vec![coupled, four, ("mapping.angle", 3)], true),
        // Three channels also take two bits, but have no channel 3.
        (3, vec![coupled, four, ("mapping.angle", 3)], false),
        (3, vec![coupled, four, ("mapping.magnitude", 3)], false),
        (3, vec![coupled, four], true),
        (4, vec![coupled, submaps, four], true),
        (4, vec![submaps, four, ("mapping.mux", 2)], false),
    ] {
        let bytes = silent_ogg_with_setup(13, channels, 32003, setup_with(&changes));
        assert_eq!(
            decode_audio(&bytes).is_ok(),
            valid,
            "{channels} {changes:?}"
        );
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
    // The end mark belongs to the page's last segment, so the final granule
    // does not trim when that segment is the unfinished packet's.
    let mut short = prefix.clone();
    short.extend_from_slice(&page(13, 3, 0, 48, &[1, 1], &body[..2]));
    short.extend_from_slice(&page(13, 4, 4, 91, &[1, 255], &body[2..]));
    assert_eq!(decode_audio(&short).unwrap().streams[0].frames(), 96);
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
fn negative_granules_and_reserved_page_flags_are_accepted() {
    let mut prefix = silent_ogg(13, 2, 32003);
    prefix.truncate(prefix.len() - 33);
    let frames = |pages: [(u8, i64); 3]| {
        let mut bytes = prefix.clone();
        for (index, (flags, granule)) in pages.into_iter().enumerate() {
            let body = [[0u8], [2], [0]][index];
            let sequence = 3 + index as u32;
            bytes.extend_from_slice(&page(13, sequence, flags, granule as u64, &[1], &body));
        }
        decode_audio(&bytes).unwrap().streams[0].frames()
    };
    assert_eq!(frames([(0, -5), (8, 43), (0xf4, 91)]), 96);
    assert_eq!(frames([(0, 0), (0, -5), (4, 43)]), 96);
    assert_eq!(frames([(0, 0), (0, 48), (4, -5)]), 48);
    // A packet without audio makes the next granule a first one.
    let mut gap = prefix.clone();
    gap.extend_from_slice(&page(13, 3, 0, 48, &[1, 1], &[0, 2]));
    gap.extend_from_slice(&page(13, 4, 4, 91, &[1, 1], &[1, 0]));
    assert_eq!(decode_audio(&gap).unwrap().streams[0].frames(), 96);
    // Minus one is not a position.
    assert_eq!(frames([(0, 0), (0, -1), (4, 91)]), 91);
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
