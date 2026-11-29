use super::*;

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

fn hash(pixels: &Pixels) -> u64 {
    pixels
        .as_raw()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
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
    assert_eq!(hash(&crate::decode(&jpeg).unwrap()), 0x1ae5_f01c_e1de_7595);
}

#[test]
fn decodes_restart_intervals_and_progressive_refinement_at_odd_dimensions() {
    for progressive in [false, true] {
        let jpeg = restarted_jpeg(progressive);
        let pixels = crate::decode(&jpeg).unwrap();
        assert_eq!(pixels.dimensions(), (17, 9));
        // Both scans encode the same blocks. The hash is from libjpeg ISLOW.
        assert_eq!(hash(&pixels), 0x9635_8c24_f0fd_dd4b);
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
