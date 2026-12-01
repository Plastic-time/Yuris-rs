use super::{bits::Bits, tables, transform::inverse_dct};

#[test]
fn exact_half_ties_do_not_accumulate_a_negative_reference_bias() {
    for position in [4, 32, 36] {
        let mut coefficients = [0; 64];
        coefficients[0] = -17;
        coefficients[position] = 3;
        // These basis products are exactly +/- 1/8. Their outputs are
        // -1.75 and -2.5; round half upward, as for the DC-only shortcut.
        assert_eq!(inverse_dct(&coefficients), [-2; 64]);
    }
}

fn matrix() -> [[f64; 8]; 8] {
    std::array::from_fn(|x| {
        std::array::from_fn(|k| {
            let scale = if k == 0 { 0.5_f64.sqrt() } else { 1.0 };
            scale * ((2 * x + 1) as f64 * k as f64 * std::f64::consts::PI / 16.0).cos() / 2.0
        })
    })
}

#[test]
fn ieee_1180_idct_error_bounds() {
    let matrix = matrix();
    let mut seed = 1_u32;
    for (low, high) in [(-256, 255), (-5, 5), (-300, 300)] {
        let mut error = [0_i64; 64];
        let mut squared = [0_i64; 64];
        for _ in 0..10_000 {
            let input: [f64; 64] = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (low + (seed % (high - low + 1) as u32) as i32) as f64
            });
            let mut block = [0_i16; 64];
            for v in 0..8 {
                for u in 0..8 {
                    let mut sum = 0.0;
                    for y in 0..8 {
                        for x in 0..8 {
                            sum += matrix[y][v] * input[y * 8 + x] * matrix[x][u];
                        }
                    }
                    block[v * 8 + u] = (sum + 0.5).floor() as i16;
                }
            }
            let output = inverse_dct(&block);
            for y in 0..8 {
                for x in 0..8 {
                    let mut sum = 0.0;
                    for v in 0..8 {
                        for u in 0..8 {
                            sum += matrix[y][v] * f64::from(block[v * 8 + u]) * matrix[x][u];
                        }
                    }
                    let expected = (sum + 0.5).floor().clamp(-256.0, 255.0) as i16;
                    let index = y * 8 + x;
                    let difference = i64::from(output[index]) - i64::from(expected);
                    assert!(difference.abs() <= 1);
                    error[index] += difference;
                    squared[index] += difference * difference;
                }
            }
        }
        // IEEE 1180: peak error <=1, per-position mean <=.015,
        // per-position MSE <=.06, overall MSE <=.02, overall mean <=.0015.
        assert!(error.iter().all(|e| e.abs() <= 150), "{error:?}");
        assert!(squared.iter().all(|e| *e <= 600), "{squared:?}");
        assert!(squared.iter().sum::<i64>() <= 12_800);
        assert!(error.iter().sum::<i64>().abs() <= 960);
    }
}

#[test]
fn idct_zero_dc_and_coefficient_limits() {
    assert_eq!(inverse_dct(&[0; 64]), [0; 64]);
    for dc in [-2048, -1024, -8, 8, 1024, 2047] {
        let mut block = [0; 64];
        block[0] = dc;
        let expected = ((i32::from(dc) + 4) >> 3).clamp(-256, 255) as i16;
        assert_eq!(inverse_dct(&block), [expected; 64]);
    }
    for value in [i16::MIN, -2048, 2047, i16::MAX] {
        assert!(
            inverse_dct(&[value; 64])
                .iter()
                .all(|x| (-256..=255).contains(x))
        );
    }
}

#[test]
fn all_vlc_assignments_are_prefix_free_and_reachable() {
    for (codes, count) in [
        (&tables::AC, 113),
        (&tables::ADDRESS, 35),
        (&tables::PATTERN, 64),
        (&tables::MOTION, 33),
        (&tables::INTRA, 2),
        (&tables::PREDICTED, 7),
        (&tables::BIDIRECTIONAL, 11),
        (&tables::DC_LUMA, 12),
        (&tables::DC_CHROMA, 12),
    ] {
        assert_eq!(codes.codes().len(), count);
        for (i, code) in codes.codes().iter().enumerate() {
            for other in &codes.codes()[i + 1..] {
                let common = code.len.min(other.len);
                assert_ne!(
                    code.bits >> (code.len - common),
                    other.bits >> (other.len - common)
                );
            }
            let bytes = (u32::from(code.bits) << (32 - code.len)).to_be_bytes();
            let mut reader = Bits::new(&bytes);
            assert_eq!(reader.vlc(codes).unwrap(), code.value);
            assert_eq!(reader.position(), usize::from(code.len));
        }
    }
    let mut patterns: Vec<_> = tables::PATTERN
        .codes()
        .iter()
        .map(|code| code.value)
        .collect();
    patterns.sort_unstable();
    assert_eq!(patterns, (0..64).collect::<Vec<_>>());
    let mut motion: Vec<_> = tables::MOTION
        .codes()
        .iter()
        .map(|code| code.value)
        .collect();
    motion.sort_unstable();
    assert_eq!(motion, (-16..=16).collect::<Vec<_>>());
}

#[test]
fn bounded_bit_reads_and_invalid_vlc() {
    let data = [0x93, 0xda, 0x61];
    let mut bits = Bits::new(&data);
    assert_eq!(bits.read(4).unwrap(), 9);
    assert_eq!(bits.read(7).unwrap(), 30);
    assert_eq!(bits.read(13).unwrap(), 6753);
    assert!(bits.read(1).is_err());
    assert!(Bits::new(&[]).vlc(&tables::AC).is_err());
    assert!(Bits::new(&[0; 3]).vlc(&tables::AC).is_err());
}

#[test]
fn full_width_unaligned_and_short_tail_bit_reads() {
    let data = [0xa3, 0x1d, 0x7b, 0xe9, 0x52, 0x8c, 0xf0, 0x67, 0x91];
    for length in 1..=data.len() {
        for offset in 0..length * 8 {
            for count in 0..=32.min(length * 8 - offset) {
                let mut bits = Bits::new(&data[..length]);
                for _ in 0..offset {
                    bits.read(1).unwrap();
                }
                let expected = (offset..offset + count).fold(0_u32, |value, index| {
                    (value << 1) | u32::from((data[index / 8] >> (7 - index % 8)) & 1)
                });
                assert_eq!(
                    bits.read(count as u8).unwrap(),
                    expected,
                    "length={length} offset={offset} count={count}"
                );
            }
        }
    }
}
