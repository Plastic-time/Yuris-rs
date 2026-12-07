use super::*;

mod rows;

fn segment(image: &mut Vec<u8>, marker: u8, data: &[u8]) {
    image.extend([0xff, marker]);
    image.extend((data.len() as u16 + 2).to_be_bytes());
    image.extend(data);
}

const BLOCKS: [(i32, i32); 6] = [(-17, -1), (161, -7), (-133, 2), (23, 3), (97, 0), (-35, 9)];

enum Scan {
    Sequential,
    Dc,
    Ac,
    Refine,
}

fn emit_bits(output: &mut Vec<u8>, value: i32, width: u32) {
    output.extend((0..width).rev().map(|offset| ((value >> offset) & 1) as u8));
}

fn emit_coefficient(output: &mut Vec<u8>, value: i32) {
    let size = u32::BITS - value.unsigned_abs().leading_zeros();
    let amplitude = if value < 0 {
        (1 << size) - 1 + value
    } else {
        value
    };
    emit_bits(output, size as i32, 4);
    emit_bits(output, amplitude, size);
}

fn emit_entropy(image: &mut Vec<u8>, mut bits: Vec<u8>) {
    bits.resize(bits.len().next_multiple_of(8), 1);
    for chunk in bits.as_chunks::<8>().0 {
        let byte = chunk.iter().fold(0, |value, bit| value * 2 + bit);
        image.push(byte);
        if byte == 0xff {
            image.push(0);
        }
    }
}

fn entropy(image: &mut Vec<u8>, scan: Scan) {
    for (group, blocks) in BLOCKS.as_chunks::<2>().0.iter().enumerate() {
        if group != 0 {
            image.extend([0xff, 0xd0 + group as u8 - 1]);
        }
        let mut prior = 0;
        let mut bits = Vec::new();
        for &(dc, ac) in blocks {
            if matches!(scan, Scan::Sequential | Scan::Dc) {
                let diff = dc - prior;
                prior = dc;
                emit_coefficient(&mut bits, diff);
            }
            match scan {
                Scan::Dc => {}
                Scan::Sequential | Scan::Ac => {
                    let value = if matches!(scan, Scan::Ac) { ac / 2 } else { ac };
                    if value != 0 {
                        emit_coefficient(&mut bits, value);
                    }
                    emit_bits(&mut bits, 0, 4);
                }
                Scan::Refine if ac.abs() >= 2 => {
                    emit_bits(&mut bits, 0, 4);
                    emit_bits(&mut bits, ac.abs() & 1, 1);
                }
                Scan::Refine => {
                    if ac != 0 {
                        emit_bits(&mut bits, 1, 4);
                        emit_bits(&mut bits, i32::from(ac > 0), 1);
                    }
                    emit_bits(&mut bits, 0, 4);
                }
            }
        }
        emit_entropy(image, bits);
    }
}

fn restarted_jpeg(progressive: bool) -> Vec<u8> {
    let mut out = vec![0xff, 0xd8];
    let mut quantization = [1; 65];
    quantization[..3].copy_from_slice(&[0, 13, 19]);
    segment(&mut out, 0xdb, &quantization);
    let frame = if progressive { 0xc2 } else { 0xc0 };
    segment(&mut out, frame, &[8, 0, 9, 0, 17, 1, 1, 17, 0]);
    let mut huffman = Vec::new();
    // Each used category gets its own four-bit Huffman code.
    for (class, codes) in [(0, 12), (16, 8)] {
        huffman.extend([class, 0, 0, 0, codes]);
        huffman.extend([0; 12]);
        huffman.extend(0..codes);
    }
    segment(&mut out, 0xc4, &huffman);
    segment(&mut out, 0xdd, &[0, 2]);
    if progressive {
        for (start, end, approximation, scan) in [
            (0, 0, 0, Scan::Dc),
            (1, 63, 1, Scan::Ac),
            (1, 63, 16, Scan::Refine),
        ] {
            segment(&mut out, 0xda, &[1, 1, 0, start, end, approximation]);
            entropy(&mut out, scan);
        }
    } else {
        segment(&mut out, 0xda, &[1, 1, 0, 0, 63, 0]);
        entropy(&mut out, Scan::Sequential);
    }
    out.extend([0xff, 0xd9]);
    out
}

fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The engine's writer runs libjpeg 6b's ISLOW encoder. The expected hashes
/// are libjpeg ISLOW output (libjpeg-turbo through Pillow: 4:2:0, baseline,
/// standard tables), not native exports. They cover the quality scaling,
/// color conversion, DCT, entropy coding and edge padding.
#[test]
fn encoder_matches_libjpeg_islow_for_noise_and_hard_edges() {
    let rgba = |rgb: &[u8]| -> Vec<u8> {
        rgb.as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[red, green, blue]| [red, green, blue, 255])
            .collect()
    };
    let mut state = 0x2545_f491u32;
    let noise: Vec<_> = (0..33 * 33 * 3)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    for (quality, expected) in [
        (1, 0x9424_07a9_fcdf_96f4),
        (24, 0x1a96_b424_8114_92ed),
        (50, 0x69e9_31dc_10d6_f993),
        (75, 0xae6c_f278_c790_f04b),
        (100, 0x20de_1e3f_902c_90f4),
    ] {
        let jpeg = encode(&rgba(&noise), 33, 33, quality).unwrap();
        assert_eq!(hash(&jpeg), expected, "noise at quality {quality}");
    }
    // Flat 8x8 tiles, cut off at both edges. Each color sits exactly on the
    // rounding boundary of one of Y, Cr and Cb.
    let colors = [[201, 149, 17], [250, 11, 11], [0, 0, 251]];
    let tiles: Vec<_> = (0..15)
        .flat_map(|y| (0..17).map(move |x| (x / 8 + y / 8) % 3))
        .flat_map(|tile| colors[tile])
        .collect();
    let jpeg = encode(&rgba(&tiles), 17, 15, 100).unwrap();
    assert_eq!(hash(&jpeg), 0xe888_b45c_bcc0_0ae2);
}

#[test]
fn game_loader_reads_the_prefix_of_cmyk_scanlines() {
    for (transform, expected) in [(0, [40, 80, 120, 180, 40]), (2, [226, 193, 255, 180, 226])] {
        let mut jpeg = vec![0xff, 0xd8];
        segment(
            &mut jpeg,
            0xee,
            &[b'A', b'd', b'o', b'b', b'e', 0, 100, 0, 0, 0, 0, transform],
        );
        let mut quantization = [8; 65];
        quantization[0] = 0;
        segment(&mut jpeg, 0xdb, &quantization);
        segment(
            &mut jpeg,
            0xc0,
            &[8, 0, 1, 0, 5, 4, 1, 17, 0, 2, 17, 0, 3, 17, 0, 4, 17, 0],
        );
        let mut huffman = vec![0, 0, 0, 0, 8];
        huffman.extend([0; 12]);
        huffman.extend(0..8);
        huffman.extend([16, 1]);
        huffman.extend([0; 16]);
        segment(&mut jpeg, 0xc4, &huffman);
        segment(&mut jpeg, 0xda, &[4, 1, 0, 2, 0, 3, 0, 4, 0, 0, 63, 0]);
        let mut bits = Vec::new();
        for sample in [40, 80, 120, 180] {
            emit_coefficient(&mut bits, sample - 128);
            bits.push(0);
        }
        emit_entropy(&mut jpeg, bits);
        jpeg.extend([0xff, 0xd9]);
        let bitmap = crate::decode_asset(&jpeg, 555).unwrap();
        assert_eq!(bitmap.size(), (5, 1));
        assert!(!bitmap.has_alpha());
        for (x, value) in expected.into_iter().enumerate() {
            assert_eq!(
                bitmap.pixel((x as i64, 0)),
                Some([value, value, value, 255])
            );
        }
    }
}

#[test]
fn inverse_dct_keeps_the_version_specific_overflow_clipping() {
    let mut dc = [0; 64];
    dc[0] = 4096;
    let quantizers = [1; 64];
    // Four-leaf scalar 0x45f1bc and Erewhon SSE2 0x4a3b10.
    assert_eq!(inverse_dct(&dc, &quantizers, false), [0; 64]);
    assert_eq!(inverse_dct(&dc, &quantizers, true), [255; 64]);
}

#[test]
fn packed_inverse_dct_shortcuts_only_a_block_of_one_row() {
    let mut block = [0; 64];
    (block[0], block[1]) = (9000, 1);
    let quantizers = [1; 64];
    // The shortcut wraps the scaled DC word, and the general pass saturates it.
    assert_eq!(inverse_dct(&block, &quantizers, true), [0; 64]);
    block[8] = 1;
    assert_eq!(inverse_dct(&block, &quantizers, true), [255; 64]);
}

#[test]
fn decodes_color_with_islow_rounding() {
    let mut state = 0xcabf_03f5u32;
    let samples: Vec<_> = (0..19 * 13 * 3)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 79)
        .encode(&samples, 19, 13, image::ExtendedColorType::Rgb8)
        .unwrap();
    // libjpeg ISLOW. The prior decoder differed in 13 of the 247 pixels.
    assert_eq!(
        hash(crate::decode(&jpeg).unwrap().as_raw()),
        0x1ae5_f01c_e1de_7595
    );
}

#[test]
fn decodes_restart_intervals_and_progressive_refinement_at_odd_dimensions() {
    for progressive in [false, true] {
        let jpeg = restarted_jpeg(progressive);
        let pixels = crate::decode(&jpeg).unwrap();
        assert_eq!(pixels.dimensions(), (17, 9));
        // Both scans encode the same blocks. The hash is from libjpeg ISLOW.
        assert_eq!(hash(pixels.as_raw()), 0x9635_8c24_f0fd_dd4b);
        let mut out_of_order = jpeg.clone();
        let restart = jpeg
            .windows(2)
            .position(|pair| pair == [0xff, 0xd0])
            .unwrap();
        out_of_order[restart + 1] = 0xd1;
        assert!(crate::decode(&out_of_order).is_err());
        assert!(crate::decode(&jpeg[..jpeg.len() - 3]).is_err());
    }
}

/// Numeric images encoded with libjpeg, or with fixed eight-bit codes where an
/// encoder would not write that layout. The hashes are libjpeg ISLOW output.
fn bytes(hex: &str) -> Vec<u8> {
    let digits: Vec<_> = hex
        .bytes()
        .map(|b| (b as char).to_digit(16).unwrap() as u8)
        .collect();
    digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[high, low]| high * 16 + low)
        .collect()
}

fn asset(jpeg: &[u8], version: u32) -> u64 {
    hash(
        crate::decode_asset(jpeg, version)
            .unwrap()
            .pixels_mut()
            .unwrap()
            .as_raw(),
    )
}

#[test]
fn matches_libjpeg_for_subsampled_progressive_and_separate_scans() {
    for (name, jpeg, expected) in [
        ("H2V2", H2V2, 0xc3cd_7684_44ca_30c9),
        ("H2V1", H2V1, 0x91ed_3a14_be40_9acf),
        ("NARROW", NARROW, 0xdc2e_6ee0_1b62_f5e7),
        ("PROGRESSIVE", PROGRESSIVE, 0x8406_728b_5bac_9c14),
        ("SEPARATE", SEPARATE, 0x1084_4ea8_50b6_270e),
        ("ADOBE_RGB", ADOBE_RGB, 0x55ae_31a3_c77b_62a6),
        ("LETTERS", LETTERS, 0x3556_d202_5256_3958),
    ] {
        for version in [247, 290, 555] {
            assert_eq!(asset(&bytes(jpeg), version), expected, "{name} {version}");
        }
    }
}

#[test]
fn each_version_selects_its_own_overflow_arithmetic() {
    // The plain C and SIMD paths of libjpeg differ on these coefficients.
    for (jpeg, scalar, packed) in [
        (WIDE, 0x85c9_99b1_2743_4d56, 0x1fe0_490d_3e64_5a45),
        (EXTREME, 0x8958_f69d_1e03_0bf5, 0xe984_d74a_3e75_2688),
    ] {
        assert_eq!(asset(&bytes(jpeg), 247), scalar);
        for version in [290, 481, 500, 555] {
            assert_eq!(asset(&bytes(jpeg), version), packed, "{version}");
        }
    }
}

#[test]
fn component_letters_select_rgb_without_a_jfif_header() {
    let mut jpeg = bytes(LETTERS);
    jpeg.drain(2..18);
    assert_eq!(asset(&jpeg, 555), 0x3556_d202_5256_3958);
    jpeg.splice(
        2..2,
        [
            0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0,
        ],
    );
    assert_eq!(asset(&jpeg, 555), 0x90c4_6025_b9f3_ff2c);
}

#[test]
fn bytes_between_segments_and_a_missing_end_marker_are_skipped() {
    let jpeg = bytes(H2V2);
    let expected = asset(&jpeg, 555);
    let body = &jpeg[..jpeg.len() - 2];
    let fill: [&[u8]; 7] = [
        &[],
        &[0xff],
        &[0, 0],
        &[0x0a, 0xff, 0xd9],
        &[0xff, 0, 0xff, 0xd9],
        &[0xff, 0xff, 0xd9],
        &[0xff, 0xd0, 0xff, 0xd9],
    ];
    for end in fill {
        assert_eq!(asset(&[body, end].concat(), 555), expected, "{end:?}");
    }
    let table = jpeg
        .windows(2)
        .position(|pair| pair == [0xff, 0xdb])
        .unwrap();
    let mut spaced = jpeg.clone();
    spaced.splice(table..table, [7, 0xff, 0, 9, 0xff]);
    assert_eq!(asset(&spaced, 555), expected);
    // An unfinished scan is still an error.
    assert!(crate::decode_asset(&body[..body.len() - 8], 555).is_err());
}

/// Segments of a one-color file, its scan headers and one-bit entropy bytes.
fn assemble(tables: &[(u8, &[u8])], frame: (u8, &[u8]), scans: &[&[u8]]) -> Vec<u8> {
    let mut out = vec![0xff, 0xd8];
    for (tag, data) in tables {
        segment(&mut out, *tag, data);
    }
    segment(&mut out, frame.0, frame.1);
    for scan in scans {
        segment(&mut out, 0xda, scan);
        out.extend([0; 8]);
    }
    out.extend([0xff, 0xd9]);
    out
}

#[test]
fn malformed_headers_are_rejected_by_their_own_rule() {
    let quantizer = |value, index| {
        let mut data = [1; 65];
        data[0] = index;
        data[64] = value;
        data
    };
    let code = |class, counts: &[u8], symbols: &[u8]| {
        let mut data = vec![class];
        data.extend(counts);
        data.resize(17, 0);
        data.extend(symbols);
        data
    };
    let good = [quantizer(1, 0), quantizer(1, 1)];
    let (dc, ac) = (code(0, &[1], &[0]), code(16, &[1], &[0]));
    let tables: Vec<(u8, &[u8])> =
        vec![(0xdb, &good[0]), (0xdb, &good[1]), (0xc4, &dc), (0xc4, &ac)];
    let gray: &[u8] = &[8, 0, 8, 0, 8, 1, 1, 17, 0];
    let color = |factors: [u8; 3], ids: [u8; 3]| {
        let mut frame = vec![8, 0, 16, 0, 16, 3];
        for (factor, id) in factors.into_iter().zip(ids) {
            frame.extend([id, factor, 0]);
        }
        frame
    };
    let one: &[u8] = &[1, 1, 0, 0, 63, 0];
    let file = |frame: (u8, &[u8]), scans: &[&[u8]]| assemble(&tables, frame, scans);
    let rejected = |jpeg: Vec<u8>, text: &str| {
        let error = crate::decode_asset(&jpeg, 555).err().expect(text);
        assert!(error.to_string().contains(text), "{error} / {text}");
    };
    let with = |tag, data: &[u8]| {
        let mut all = tables.clone();
        all.push((tag, data));
        assemble(&all, (0xc0, gray), &[one])
    };
    assert!(crate::decode_asset(&file((0xc0, gray), &[one]), 555).is_ok());
    assert!(crate::decode_asset(&file((0xc1, gray), &[one]), 555).is_ok());
    rejected(with(0xdb, &quantizer(0, 0)), "zero quantizer");
    rejected(with(0xdb, &quantizer(1, 4)), "quantization table");
    rejected(with(0xdb, &quantizer(1, 32)), "quantization table");
    rejected(with(0xc4, &code(4, &[1], &[0])), "table selector");
    rejected(with(0xc4, &code(32, &[1], &[0])), "table selector");
    rejected(with(0xc4, &code(0, &[], &[])), "symbol count");
    // Two one-bit codes would use the all-ones code.
    let full = code(0, &[2], &[0, 1]);
    rejected(with(0xc4, &full), "overfull");
    let over = code(0, &[0, 5], &[0, 1, 2, 3, 4]);
    rejected(with(0xc4, &over), "overfull");

    rejected(file((0xc3, gray), &[one]), "unsupported marker");
    rejected(file((0xc9, gray), &[one]), "unsupported marker");
    rejected(
        file((0xc0, &[12, 0, 8, 0, 8, 1, 1, 17, 0]), &[one]),
        "eight-bit",
    );
    rejected(
        file((0xc0, &[8, 0, 8, 0, 8, 2, 1, 17, 0, 2, 17, 0]), &[one]),
        "component list",
    );
    rejected(
        file((0xc0, &[8, 0, 8, 0, 8, 1, 1, 17, 4]), &[one]),
        "sampling factors",
    );
    rejected(
        file((0xc0, &[8, 0, 8, 0, 8, 1, 1, 81, 0]), &[one]),
        "sampling factors",
    );
    rejected(
        file((0xc0, &[8, 0, 8, 0, 8, 1, 1, 16, 0]), &[one]),
        "sampling factors",
    );
    rejected(
        file((0xc0, &color([17; 3], [1, 2, 1])), &[one]),
        "component IDs",
    );
    rejected(
        file((0xc0, &color([49, 33, 17], [1, 2, 3])), &[one]),
        "MCU sampling",
    );
    rejected(
        file((0xc0, &color([19, 18, 17], [1, 2, 3])), &[one]),
        "MCU sampling",
    );
    let large = [8, 32, 0, 32, 0, 1, 1, 17, 0];
    rejected(file((0xc0, &large), &[one]), "dimensions");
    let mut twice = file((0xc0, gray), &[one]);
    twice.truncate(twice.len() - 2);
    segment(&mut twice, 0xc0, gray);
    rejected(twice, "multiple frame");

    for scan in [
        &[1, 1, 0, 0, 62, 0],
        &[1, 1, 0, 1, 63, 0],
        &[1, 1, 0, 0, 63, 1],
    ] as [&[u8]; 3]
    {
        rejected(file((0xc0, gray), &[scan]), "spectral selection");
    }
    for scan in [
        &[1, 1, 0, 0, 1, 0],
        &[1, 1, 0, 2, 1, 0],
        &[1, 1, 0, 1, 64, 0],
        &[1, 1, 0, 0, 0, 14],
        &[1, 1, 0, 0, 0, 0x20],
    ] as [&[u8]; 5]
    {
        rejected(file((0xc2, gray), &[scan]), "spectral selection");
    }
    let frame = color([17; 3], [1, 2, 3]);
    let dc_scan: &[u8] = &[3, 1, 0, 2, 0, 3, 0, 0, 0, 0];
    let ac_scan: &[u8] = &[3, 1, 0, 2, 0, 3, 0, 1, 63, 0];
    rejected(
        file((0xc2, &frame), &[dc_scan, ac_scan]),
        "spectral selection",
    );
    rejected(
        file((0xc0, gray), &[&[2, 1, 0, 1, 0, 0, 63, 0]]),
        "component count",
    );
    rejected(
        file((0xc0, gray), &[&[1, 2, 0, 0, 63, 0]]),
        "unknown component",
    );
    rejected(
        file((0xc0, gray), &[&[1, 1, 64, 0, 63, 0]]),
        "invalid Huffman table",
    );
    rejected(
        file((0xc0, gray), &[&[1, 1, 16, 0, 63, 0]]),
        "no Huffman table",
    );
    rejected(
        file((0xc0, gray), &[&[1, 1, 1, 0, 63, 0]]),
        "no Huffman table",
    );
    rejected(
        file((0xc0, &[8, 0, 8, 0, 8, 1, 1, 17, 2]), &[one]),
        "no quantization table",
    );
    rejected(file((0xc0, gray), &[one, one]), "repeats or refines");
    let refine: &[u8] = &[1, 1, 0, 0, 0, 0x10];
    rejected(file((0xc2, gray), &[refine]), "repeats or refines");
    let first: &[u8] = &[1, 1, 0, 0, 0, 2];
    rejected(file((0xc2, gray), &[first, refine]), "repeats or refines");
    rejected(
        file((0xc2, gray), &[&[1, 1, 0, 1, 63, 0]]),
        "missing a DC scan",
    );
    rejected(file((0xc0, &frame), &[one]), "missing a DC scan");
}

/// DC and AC codes of [`coded`], four bits each.
const DC: [u8; 13] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17];
const AC: [u8; 8] = [0, 1, 2, 0x10, 0x20, 0xf0, 0x81, 0xf1];

#[derive(Clone, Copy)]
enum Code {
    /// A DC category with its extra bits.
    Dc(u8, i32),
    /// An AC symbol with its extra bits.
    Ac(u8, i32),
    Bit(i32),
    Restart(u8),
    Table(u8),
}
use Code::{Ac, Bit, Dc, Restart, Table};

/// A file whose scans are headers followed by the listed codes.
fn coded(kind: u8, frame: &[u8], extra: &[(u8, &[u8])], scans: &[(&[u8], &[Code])]) -> Vec<u8> {
    let mut out = vec![0xff, 0xd8];
    let quantization = |value| {
        let mut data = [value; 65];
        data[0] = 0;
        data
    };
    segment(&mut out, 0xdb, &quantization(16));
    for (class, symbols) in [(0, &DC[..]), (16, &AC[..])] {
        let mut huffman = vec![class, 0, 0, 0, symbols.len() as u8];
        huffman.extend([0; 12]);
        huffman.extend(symbols);
        segment(&mut out, 0xc4, &huffman);
    }
    for (tag, data) in extra {
        segment(&mut out, *tag, data);
    }
    segment(&mut out, kind, frame);
    for (header, codes) in scans {
        if let [Table(value)] = codes {
            segment(&mut out, 0xdb, &quantization(*value));
            continue;
        }
        segment(&mut out, 0xda, header);
        let mut bits = Vec::new();
        for &code in *codes {
            match code {
                Dc(size, extra) => {
                    let at = DC.iter().position(|&dc| dc == size).unwrap();
                    emit_bits(&mut bits, at as i32, 4);
                    emit_bits(&mut bits, extra, size.into());
                }
                Ac(symbol, extra) => {
                    let at = AC.iter().position(|&ac| ac == symbol).unwrap();
                    emit_bits(&mut bits, at as i32, 4);
                    let width = match symbol {
                        0xf0 => 0,
                        _ if symbol & 15 == 0 => symbol >> 4,
                        _ => symbol & 15,
                    };
                    emit_bits(&mut bits, extra, width.into());
                }
                Bit(value) => emit_bits(&mut bits, value, 1),
                Restart(tag) => {
                    emit_entropy(&mut out, std::mem::take(&mut bits));
                    out.extend([0xff, tag]);
                }
                Table(_) => {}
            }
        }
        emit_entropy(&mut out, bits);
    }
    out.extend([0xff, 0xd9]);
    out
}

#[test]
fn entropy_codes_follow_their_own_rules() {
    let gray: &[u8] = &[8, 0, 8, 0, 8, 1, 1, 17, 0];
    let one: &[u8] = &[1, 1, 0, 0, 63, 0];
    let (dc, dc1): (&[u8], &[u8]) = (&[1, 1, 0, 0, 0, 0], &[1, 1, 0, 0, 0, 1]);
    let (dc2, fine1): (&[u8], &[u8]) = (&[1, 1, 0, 0, 0, 2], &[1, 1, 0, 0, 0, 0x21]);
    let (ac, at17): (&[u8], &[u8]) = (&[1, 1, 0, 1, 63, 0], &[1, 1, 0, 17, 17, 0]);
    let fine0: &[u8] = &[1, 1, 0, 0, 0, 0x10];
    let pixels = |jpeg: Vec<u8>| asset(&jpeg, 555);
    let rejected = |jpeg: Vec<u8>, text: &str| {
        let error = crate::decode_asset(&jpeg, 555).err().expect(text);
        assert!(error.to_string().contains(text), "{error} / {text}");
    };
    let single = |codes: &[Code]| coded(0xc0, gray, &[], &[(one, codes)]);
    let staged = |scans: &[(&[u8], &[Code])]| coded(0xc2, gray, &[], scans);

    // A run of sixteen zeros, then a coefficient, in one scan or on its own.
    let start: (&[u8], &[Code]) = (dc, &[Dc(5, 20)]);
    let long = staged(&[start, (ac, &[Ac(0xf0, 0), Ac(1, 1), Ac(0, 0)])]);
    let short = staged(&[start, (at17, &[Ac(1, 1)])]);
    assert_eq!(pixels(long), pixels(short));
    let zeros = [Ac(0xf0, 0); 4];
    let line = [&[Dc(0, 0)], &zeros[..]].concat();
    rejected(single(&line), "zero run exceeds");
    let line = [&[Dc(0, 0)], &zeros[1..], &[Ac(0xf1, 1)]].concat();
    rejected(single(&line), "run exceeds spectral");
    rejected(single(&[Dc(0, 0), Ac(0x10, 0)]), "progressive code");
    rejected(single(&[Dc(17, 0), Ac(0, 0)]), "magnitude");
    rejected(single(&[Dc(16, 0xffff), Ac(0, 0)]), "signed 16-bit");
    rejected(staged(&[start, (ac, &[Ac(0x10, 1)])]), "past the end");
    rejected(staged(&[(ac, &[Ac(0, 0)])]), "missing a DC scan");

    // The same DC value in one, two and three passes.
    let whole = pixels(staged(&[(dc, &[Dc(3, 7)])]));
    let twice = staged(&[(dc1, &[Dc(2, 3)]), (fine0, &[Bit(1)])]);
    assert_eq!(pixels(twice), whole);
    let thrice = staged(&[(dc2, &[Dc(1, 1)]), (fine1, &[Bit(1)]), (fine0, &[Bit(1)])]);
    assert_eq!(pixels(thrice), whole);

    // A component keeps the quantization table of its first scan.
    let scans = [(dc, &[Dc(5, 20)][..]), (ac, &[Ac(1, 1), Ac(0, 0)])];
    let kept = staged(&[scans[0], (&[], &[Table(99)]), scans[1]]);
    assert_eq!(pixels(kept), pixels(staged(&scans)));

    // Restart markers count to seven and start over.
    let tag = |n: u8| 0xd0 + n % 8;
    let codes: Vec<Code> = (0..10)
        .flat_map(|n| [Dc(0, 0), Ac(0, 0), Restart(tag(n))])
        .take(29)
        .collect();
    let wide = [8, 0, 8, 0, 80, 1, 1, 17, 0];
    let file = coded(0xc0, &wide, &[(0xdd, &[0, 1])], &[(one, &codes)]);
    assert!(crate::decode_asset(&file, 555).is_ok());
}

#[test]
fn the_header_alone_gives_the_size_of_an_eight_bit_frame() {
    let image = |kind: u8, precision: u8, channels: u8, before: &[u8]| {
        let mut bytes = vec![0xff, 0xd8];
        bytes.extend(before);
        segment(&mut bytes, kind, &[precision, 0, 5, 0, 7, channels]);
        bytes
    };
    for kind in 0xc0..=0xc2 {
        for channels in [1, 3, 4] {
            let size = header_size(&image(kind, 8, channels, &[])).unwrap();
            assert_eq!(size, (7, 5, channels));
        }
        for channels in [0, 2, 5] {
            assert!(header_size(&image(kind, 8, channels, &[])).is_err());
        }
        assert!(header_size(&image(kind, 12, 3, &[])).is_err());
    }
    assert!(header_size(&image(0xc3, 8, 3, &[])).is_err());
    // A scan or the end of the image comes before any later frame header.
    for before in [&[0xff, 0xda, 0, 2][..], &[0xff, 0xd9, 0, 2]] {
        assert!(header_size(&image(0xc0, 8, 3, before)).is_err());
    }
    for before in [&[0xff, 0x01][..], &[0xff, 0xd0], &[0xff, 0xe0, 0, 2]] {
        assert!(header_size(&image(0xc0, 8, 3, before)).is_ok());
    }
}

#[test]
fn chroma_with_a_quarter_of_the_rows_is_repeated() {
    // Luma 2x4 and chroma 1x1, two MCUs whose Cr differs.
    let frame = [8, 0, 32, 0, 32, 3, 1, 0x24, 0, 2, 17, 0, 3, 17, 0];
    let mut codes = Vec::new();
    for cr in [0, 32] {
        codes.extend([Dc(0, 0), Ac(0, 0)].repeat(9));
        codes.extend([if cr == 0 { Dc(0, 0) } else { Dc(6, cr) }, Ac(0, 0)]);
    }
    let scan: &[u8] = &[3, 1, 0, 2, 0, 3, 0, 0, 63, 0];
    let jpeg = coded(0xc0, &frame, &[], &[(scan, &codes)]);
    let bitmap = crate::decode_asset(&jpeg, 555).unwrap();
    for (x, red) in [(0, 128), (15, 128), (16, 218), (31, 218)] {
        assert_eq!(bitmap.pixel((x, 0)).unwrap()[0], red, "{x}");
    }
}

#[test]
fn the_last_row_interpolates_within_a_full_chroma_plane() {
    let frame = [8, 0, 16, 0, 16, 3, 1, 0x22, 0, 2, 17, 0, 3, 17, 0];
    let mut codes = [Dc(0, 0), Ac(0, 0)].repeat(5);
    codes.extend([Dc(6, 32), Ac(0, 0)]);
    let scan: &[u8] = &[3, 1, 0, 2, 0, 3, 0, 0, 63, 0];
    let jpeg = coded(0xc0, &frame, &[], &[(scan, &codes)]);
    let bitmap = crate::decode_asset(&jpeg, 555).unwrap();
    for y in [0, 15] {
        assert_eq!(bitmap.pixel((15, y)).unwrap()[0], 218);
    }
}

#[test]
fn every_version_reads_cmyk_scanlines_and_unknown_transforms_as_ycck() {
    let frame = [8, 0, 8, 0, 16, 4, 1, 17, 0, 2, 17, 0, 3, 17, 0, 4, 17, 0];
    let codes: Vec<Code> = [13, 24, 28, 24, 16, 17, 18, 19]
        .into_iter()
        .flat_map(|value| [Dc(5, value), Ac(0, 0)])
        .collect();
    let scan: &[u8] = &[4, 1, 0, 2, 0, 3, 0, 4, 0, 0, 63, 0];
    let file = |marker: &[u8]| coded(0xc0, &frame, &[(0xee, marker)], &[(scan, &codes)]);
    let adobe = |transform: u8| file(&[&b"Adobe\0\x64\0\0\0\0"[..], &[transform]].concat());
    assert_ne!(asset(&adobe(0), 555), asset(&adobe(2), 555));
    assert_eq!(asset(&adobe(1), 555), asset(&adobe(2), 555));
    for version in [247, 290, 481, 500] {
        assert_eq!(asset(&adobe(0), version), asset(&adobe(0), 555));
    }
    // A short Adobe segment says nothing about the transform.
    assert_eq!(asset(&file(b"Adobe"), 555), asset(&adobe(0), 555));
    // The first four pixels of a row are the first pixel's four samples.
    let bitmap = crate::decode_asset(&adobe(0), 555).unwrap();
    let row: Vec<_> = (0..16).map(|x| bitmap.pixel((x, 0)).unwrap()[0]).collect();
    assert_eq!(row, [92, 176, 184, 176].repeat(4));
    // The general decoder converts the same samples to RGB.
    let rgb = crate::decode(&adobe(0)).unwrap();
    assert_eq!(rgb.get_pixel(0, 0).0, [63, 121, 127, 255]);
}

#[test]
fn a_file_stops_after_five_hundred_scans() {
    let mut head = vec![0xff, 0xd8];
    let mut quantization = [1; 65];
    quantization[0] = 0;
    segment(&mut head, 0xdb, &quantization);
    segment(&mut head, 0xc2, &[8, 0, 8, 0, 8, 1, 1, 17, 0]);
    for class in [0, 16] {
        let mut huffman = vec![class, 1];
        huffman.extend([0; 16]);
        segment(&mut head, 0xc4, &huffman);
    }
    // One DC scan, then every bit of every AC coefficient: 883 legal scans.
    let mut scans = vec![[1, 1, 0, 0, 0, 0]];
    for at in 1..64 {
        scans.push([1, 1, 0, at, at, 13]);
        scans.extend(
            (0..13)
                .rev()
                .map(|low| [1, 1, 0, at, at, (low + 1) << 4 | low]),
        );
    }
    let file = |count: usize| {
        let mut out = head.clone();
        for scan in &scans[..count] {
            segment(&mut out, 0xda, scan);
            out.push(0x7f);
        }
        out
    };
    assert!(crate::decode_asset(&file(500), 555).is_ok());
    let error = crate::decode_asset(&file(501), 555).err().unwrap();
    assert!(error.to_string().contains("500 scans"), "{error}");
}

#[test]
fn only_interleaved_scans_are_held_to_ten_blocks() {
    let jpeg = bytes(MANY);
    assert_eq!(asset(&jpeg, 555), 0x2849_c681_5c28_fbde);
    let scan = jpeg
        .windows(2)
        .position(|pair| pair == [0xff, 0xda])
        .unwrap();
    let mut interleaved = jpeg[..scan].to_vec();
    segment(&mut interleaved, 0xda, &[3, 1, 0, 2, 0, 3, 0, 0, 63, 0]);
    interleaved.extend(&jpeg[scan + 10..]);
    let error = crate::decode_asset(&interleaved, 555).err().unwrap();
    assert!(error.to_string().contains("ten blocks"), "{error}");
}

const H2V2: &str = "\
    ffd8ffe000104a46494600010100000100010000ffdb0043000d090a0b0a080d0b0a0b0e0e0d0f13201513121213\
    271c1e17202e2931302e292d2c333a4a3e333646372c2d405741464c4e525352323e5a615a50604a51524fffdb00\
    43010e0e0e131113261515264f352d354f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f\
    4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4fffc0001108000d001303012200021101031101ffc40017000003\
    010000000000000000000000000000060702ffc40023100001030402010500000000000000000001000204030511\
    2115413114226171a1ffc4001501010100000000000000000000000000000305ffc4001f11000103030500000000\
    00000000000000000102030413141121223151ffda000c03010002110311003f0062b8cda3e8f637faa7e66d3170\
    c60919ed3e5c61b38f6b893eed7d6d4faac6a7c88c6767bda0a3923cb5e235b761f63c45b8d311983e3a42cc180c\
    a90e93cbdc091e07842aae9a2d576205b5f4ffd9\
";
const H2V1: &str = "\
    ffd8ffe000104a46494600010100000100010000ffdb0043000d090a0b0a080d0b0a0b0e0e0d0f13201513121213\
    271c1e17202e2931302e292d2c333a4a3e333646372c2d405741464c4e525352323e5a615a50604a51524fffdb00\
    43010e0e0e131113261515264f352d354f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f\
    4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4fffc0001108000a001503012100021101031101ffc40017000003\
    010000000000000000000000000000060704ffc40027100001020403090100000000000000000001000402030511\
    2151c11214223134717281d1f1ffc4001801000203000000000000000000000000000405000203ffc4001d110002\
    020203010000000000000000000000010203041112142421ffda000c03010002110311003f0063a83d95b81da039\
    0f43ba9fcd7b28544dc03c56c3255c3a176d914e5d31f692ee02ce1bc073c08d50b7bea8ab1af82caf938a303fe8\
    0f89d7e29f024d56c4dff021b0dfb18f75e21ee9d830976cca1196b7cd8a60de8fffd9\
";
const NARROW: &str = "\
    ffd8ffe000104a46494600010100000100010000ffdb0043000d090a0b0a080d0b0a0b0e0e0d0f13201513121213\
    271c1e17202e2931302e292d2c333a4a3e333646372c2d405741464c4e525352323e5a615a50604a51524fffdb00\
    43010e0e0e131113261515264f352d354f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f\
    4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4fffc00011080005000403012200021101031101ffc40015000101\
    00000000000000000000000000000006ffc4001b10000300020300000000000000000000000001020312111321ff\
    c4001501010100000000000000000000000000000304ffc400181100020300000000000000000000000000000201\
    0312ffda000c03010002110311003f00b49b5d58de92f694fde40047622ee41a9db107ffd9\
";
const PROGRESSIVE: &str = "\
    ffd8ffe000104a46494600010100000100010000ffdb0043000e0a0b0d0b090e0d0c0d100f0e1116241716141416\
    2c20211a24342e3736332e32323a4153463a3d4e3e32324862494e56585d5e5d3845666d655a6c535b5d59ffdb00\
    43010f10101613162a17172a593b323b595959595959595959595959595959595959595959595959595959595959\
    5959595959595959595959595959595959595959ffc20011080011002103012200021101031101ffc40018000101\
    01010100000000000000000000000500040206ffc400190100020301000000000000000000000000000201030405\
    ffda000c03010002100310000001401741467895492335c5baaf4e0564770da23055d0a7ffc4001f100001030305\
    0000000000000000000000020103120022330413233242ffda00080101000105027092134dc6c920f924a4946164\
    391b0b1f0ba094ee3f6d62d476afffc4001e11000103040300000000000000000000000001031110212223313243\
    ffda0008010301013f018d5c8c260b720f218eab4fffc4001c110002020203000000000000000000000000010203\
    1333102131ffda0008010201013f01a9aca4dacbe1d156d27b78ffc4001610010101000000000000000000000000\
    00203141ffda0008010100063f02186affc4001c10000202020300000000000000000000000010013141617191b1\
    ffda0008010100013f21e949063166f4721548b252ee1683dd7fffda000c030100020003000000106b0f1c702fff\
    c4001811000203000000000000000000000000000010011171ffda0008010301013f10b291a2197fffc4001a1100\
    02020300000000000000000000000000110110213171ffda0008010201013f10758108e24dd67fffc40022100002\
    01030305010000000000000000000111002131511071f0416191a1c1f1ffda0008010100013f10004adc2e2280ba\
    d290531851c7ac0ce769fb304e19b573016ba140c100028af3120a00bb3473bcf5a47c4e2da58e2da7ffd9\
";
const SEPARATE: &str = "\
    ffd8ffe000104a46494600010100000100010000ffdb004300040302010203020204020201040203030103040103\
    02010302020104020102010101040401040301020403010102020303010201020301040303020201040101ffc000\
    11080009001103012200021100031100ffc4001f00000000000000000c0000000000000000000102030405060708\
    090a0bffc400b51000000000000000a2000000000000000000f00102030405060708090a1112131415161718191a\
    2122232425262728292a3132333435363738393a4142434445464748494a5152535455565758595a616263646566\
    6768696a7172737475767778797a8182838485868788898a9192939495969798999aa1a2a3a4a5a6a7a8a9aab1b2\
    b3b4b5b6b7b8b9bac1c2c3c4c5c6c7c8c9cad1d2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8\
    f9faffdd00040003ffda0008010100003f00053838e0e903541e00680001a07b81e806d03581bc000d082d881017\
    415003ffd0046065833c1d906903b4000640d0560778140110003e00480fe03ae0e802600fffda0008010200003f\
    0006a01f607841d407681c800071a0fd82901e0e4837c03fffda0008010300003f00079007838a0fc03d80780031\
    c0f783ba0de07401dd00ffd9\
";
const ADOBE_RGB: &str = "\
    ffd8ffee000e41646f626500640000000000ffdb0043000101040302010403010404040102030303030303010403\
    0401010302040302040203030102010203040101040302040204020304020303010103040401040102ffc0001108\
    0003000903011100021100031100ffc4001f00000000000000000c0000000000000000000102030405060708090a\
    0bffc400b51000000000000000a2000000000000000000f00102030405060708090a1112131415161718191a2122\
    232425262728292a3132333435363738393a4142434445464748494a5152535455565758595a6162636465666768\
    696a7172737475767778797a8182838485868788898a9192939495969798999aa1a2a3a4a5a6a7a8a9aab1b2b3b4\
    b5b6b7b8b9bac1c2c3c4c5c6c7c8c9cad1d2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8f9fa\
    ffda000c03010002000300003f0006d01ea06282a83240e0007a60f8884c17c1c60006f81960f208f80ca00076e0\
    fd02a82f034c1080042a831c1ba0eb82c02a00030c0ea0141ae0fa832803ffd9\
";
const LETTERS: &str = "\
    ffd8ffee000e41646f626500640000000000ffdb0043000104020103040104030304040303040304030401040303\
    0304020303010302030402010404020102030402040203030102030104010403040403040104030304ffc0001108\
    0003000903521100471100421100ffc4001f00000000000000000c0000000000000000000102030405060708090a\
    0bffc400b51000000000000000a2000000000000000000f00102030405060708090a1112131415161718191a2122\
    232425262728292a3132333435363738393a4142434445464748494a5152535455565758595a6162636465666768\
    696a7172737475767778797a8182838485868788898a9192939495969798999aa1a2a3a4a5a6a7a8a9aab1b2b3b4\
    b5b6b7b8b9bac1c2c3c4c5c6c7c8c9cad1d2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8f9fa\
    ffda000c03520047004200003f0003e0b00b40c107b01f200075a0ae0e483ae0fb02f0003e4073c1f4072819e098\
    001680ac0cb064034c138003c1066039a0c106503a0000681e407301f20282300fffd9\
";
const WIDE: &str = "\
    ffd8ffe000104a46494600010100000100010000ffdb00831028f337242bea3ae80aa545412a3227c76f8c1d3841\
    0270f05c2f6cea33a0206738b202fb627f5faa55a0514d43bb1563125f006e396e53ed570a0c4e18c36059373405\
    96746d1f565f98264648710a052d4d4cc450b96b64489134e73ff218702177747d690c28cc13880f2333210d9135\
    d2154e252f03e266b1150347fb693dffc1000b080008000801011100ffc4001f00000000000000000c0000000000\
    000000000102030405060708090a0bffc400b51000000000000000a2000000000000000000f00102030405060708\
    090a1112131415161718191a2122232425262728292a3132333435363738393a4142434445464748494a51525354\
    55565758595a6162636465666768696a7172737475767778797a8182838485868788898a9192939495969798999a\
    a1a2a3a4a5a6a7a8a9aab1b2b3b4b5b6b7b8b9bac1c2c3c4c5c6c7c8c9cad1d2d3d4d5d6d7d8d9dae1e2e3e4e5e6\
    e7e8e9eaf1f2f3f4f5f6f7f8f9faffda0008010100003f000a56c553351b302a7e173603007c430b9c451cc16458\
    5b7a2a46993602d1d29f28cf3e08c228a732fd0ffe43d095bf7803ffd9\
";
const EXTREME: &str = "\
    ffd8ffe000104a46494600010100000100010000ffdb0043009948573aaa3687fb53f503c6633867fe702c9903a7\
    405ad699e1b76791c341be1ed02a93fde62fee0349f2d256a3c0510ca188c592180f5ab7916f6d226d3215ffc000\
    0b080010001001011100ffc4001f00000000000000000c0000000000000000000102030405060708090a0bffc400\
    b51000000000000000a2000000000000000000f00102030405060708090a1112131415161718191a212223242526\
    2728292a3132333435363738393a4142434445464748494a5152535455565758595a6162636465666768696a7172\
    737475767778797a8182838485868788898a9192939495969798999aa1a2a3a4a5a6a7a8a9aab1b2b3b4b5b6b7b8\
    b9bac1c2c3c4c5c6c7c8c9cad1d2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8f9faffda0008\
    010100003f000aafc52c239e42b8a13f0148e3b2309dc1f6907964788e0bf911e39281a940c47d861f28427fcc8a\
    8a083096e891a143111ea2978f138cd03158b8a740152958c6c73f0ac74c8973d43c00280f0ba7ce880a1fc94b0a\
    0905f1c26863b9252b127230b7a02f023a8411047d3009c41fa002f3615f919744000b97617a70adde16f3054909\
    513d0442fc6473e87ccd293541fd0b3dc2e9128ec1eb848c880b40c8d5187c01ffd9\
";
const MANY: &str = "\
    ffd8ffe000104a46494600010100000100010000ffdb004300040104010302040103030404020402020204020404\
    02030201010303040403010401010401040104030404040302020104020401040401010303030302030202ffc000\
    11080003000503012200022200032200ffc4001f00000000000000000c0000000000000000000102030405060708\
    090a0bffc400b51000000000000000a2000000000000000000f00102030405060708090a1112131415161718191a\
    2122232425262728292a3132333435363738393a4142434445464748494a5152535455565758595a616263646566\
    6768696a7172737475767778797a8182838485868788898a9192939495969798999aa1a2a3a4a5a6a7a8a9aab1b2\
    b3b4b5b6b7b8b9bac1c2c3c4c5c6c7c8c9cad1d2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8\
    f9faffda0008010100003f0007ba0b20c007e01ea069007fffda0008010200003f00040028101781b606807fffda\
    0008010300003f0006bc19a0d505f07c019401ffd9\
";
