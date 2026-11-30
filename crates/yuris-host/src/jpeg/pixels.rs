const FRACTION_BITS: u32 = 13;
const COLUMN_BITS: u32 = 2;

pub(super) fn inverse_dct(block: &[i16; 64], quantization: &[u16; 64], packed: bool) -> [u8; 64] {
    if block[1..].iter().all(|&coefficient| coefficient == 0) {
        let dc = word(i64::from(block[0]) * i64::from(quantization[0]), packed);
        let dc = word(dc << COLUMN_BITS, packed);
        return [range_limit(descale_product(dc, COLUMN_BITS + 3), packed); 64];
    }
    let mut intermediate = [[0; 8]; 8];
    // The packed worker tests the whole block before taking its DC shortcut.
    let packed_dc_only = packed && block[8..].iter().all(|&coefficient| coefficient == 0);
    for x in 0..8 {
        let column = std::array::from_fn(|y| {
            let index = y * 8 + x;
            word(
                i64::from(block[index]) * i64::from(quantization[index]),
                packed,
            )
        });
        if packed_dc_only || (!packed && column[1..].iter().all(|&coefficient| coefficient == 0)) {
            for row in &mut intermediate {
                row[x] = word(column[0] << COLUMN_BITS, packed);
            }
        } else {
            for (row, value) in intermediate.iter_mut().zip(inverse_1d(column, packed)) {
                let value = descale_product(value, FRACTION_BITS - COLUMN_BITS);
                row[x] = if packed {
                    value.clamp(-32_768, 32_767)
                } else {
                    value
                };
            }
        }
    }

    let mut output = [0; 64];
    for (row, pixels) in intermediate.into_iter().zip(output.as_chunks_mut::<8>().0) {
        if !packed && row[1..].iter().all(|&coefficient| coefficient == 0) {
            pixels.fill(range_limit(
                descale_product(row[0], COLUMN_BITS + 3),
                packed,
            ));
        } else {
            for (sample, value) in pixels.iter_mut().zip(inverse_1d(row, packed)) {
                *sample = range_limit(
                    descale_product(value, FRACTION_BITS + COLUMN_BITS + 3),
                    packed,
                );
            }
        }
    }
    output
}

fn inverse_1d([dc, one, two, three, four, five, six, seven]: [i64; 8], packed: bool) -> [i64; 8] {
    // Both passes use the same even/odd factorization and Q13 weights.
    let rotation = (two + six) * 4_433;
    let even_two = rotation + two * 6_270;
    let even_six = rotation - six * 15_137;
    let dc_sum = word(dc + four, packed) << FRACTION_BITS;
    let dc_difference = word(dc - four, packed) << FRACTION_BITS;
    let even = [
        dc_sum + even_two,
        dc_difference + even_six,
        dc_difference - even_six,
        dc_sum - even_two,
    ];

    let three_seven = word(three + seven, packed);
    let one_five = word(one + five, packed);
    let left = one_five * 9_633 - three_seven * 6_436;
    let right = three_seven * 9_633 + one_five * 6_437;
    let odd = [
        one * 4_926 - seven * 7_373 + right,
        three * 4_177 - five * 20_995 + left,
        -five * 4_176 - three * 20_995 + right,
        -seven * 4_927 - one * 7_373 + left,
    ];

    let mut result = [0; 8];
    for index in 0..4 {
        result[index] = even[index] + odd[index];
        result[7 - index] = even[index] - odd[index];
    }
    result
}

fn word(value: i64, packed: bool) -> i64 {
    // PMULLW and PADDW keep the low signed word before the next multiply.
    if packed {
        i64::from(value as i16)
    } else {
        value
    }
}

fn descale_product(value: i64, bits: u32) -> i64 {
    i64::from((value + (1 << (bits - 1))) as i32 >> bits)
}

fn descale(value: i32, bits: u32) -> i32 {
    (value + (1 << (bits - 1))) >> bits
}

fn range_limit(value: i64, packed: bool) -> u8 {
    if packed {
        // The packed worker narrows to a signed byte, then adds the level shift.
        return (value + 128).clamp(0, 255) as u8;
    }
    // The 8-bit decoder indexes its post-IDCT range table with ten bits.
    let signed_index = ((value + 512) & 1023) - 512;
    (signed_index + 128).clamp(0, 255) as u8
}

pub(super) struct Plane<'a> {
    pub(super) samples: &'a [u8],
    // Interpolation stops at the visible edges, inside the padded stride.
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) stride: usize,
    pub(super) h: usize,
    pub(super) v: usize,
}

/// Writes one full-resolution row of a plane.
pub(super) fn expand_row(
    plane: &Plane<'_>,
    [max_h, max_v]: [usize; 2],
    y: usize,
    mut write: impl FnMut(usize, u8),
    width: usize,
) {
    let h_expand = max_h / plane.h;
    let v_expand = max_v / plane.v;
    let row = |y: usize| &plane.samples[y.min(plane.height - 1) * plane.stride..][..plane.width];
    let near = row(y / v_expand);
    if h_expand == 1 {
        for (x, &value) in near.iter().take(width).enumerate() {
            write(x, value);
        }
        return;
    }
    if h_expand != 2 || plane.width <= 2 || v_expand > 2 {
        for x in 0..width {
            write(x, near[x / h_expand]);
        }
        return;
    }
    let far = row(if y.is_multiple_of(2) {
        (y / 2).saturating_sub(1)
    } else {
        y / 2 + 1
    });
    if v_expand == 1 {
        fancy_row::<false>(near, near, width, write);
    } else {
        fancy_row::<true>(near, far, width, write);
    }
}

#[inline]
fn fancy_row<const VERTICAL: bool>(
    near: &[u8],
    far: &[u8],
    width: usize,
    mut write: impl FnMut(usize, u8),
) {
    let combine = |(&a, &b): (&u8, &u8)| {
        if VERTICAL {
            3 * u16::from(a) + u16::from(b)
        } else {
            u16::from(a)
        }
    };
    let mut source = near.iter().zip(far).map(combine);
    let mut center = source.next().unwrap();
    let mut left = center;
    for column in 0..width.div_ceil(2) {
        let right = source.next().unwrap_or(center);
        let (shift, even, odd) = if VERTICAL { (4, 8, 7) } else { (2, 1, 2) };
        write(2 * column, ((3 * center + left + even) >> shift) as u8);
        if 2 * column + 1 < width {
            write(2 * column + 1, ((3 * center + right + odd) >> shift) as u8);
        }
        left = center;
        center = right;
    }
}

#[derive(Clone, Copy)]
pub(super) enum ColorSpace {
    Gray,
    Rgb,
    YCbCr,
    Cmyk,
    Ycck,
}

pub(super) fn rgba_row(output: &mut [[u8; 4]], samples: &[[u8; 4]], space: ColorSpace) {
    match space {
        ColorSpace::Gray => {
            for (pixel, sample) in output.iter_mut().zip(samples) {
                *pixel = [sample[0], sample[0], sample[0], 255];
            }
        }
        ColorSpace::Rgb => {
            for (pixel, sample) in output.iter_mut().zip(samples) {
                *pixel = [sample[0], sample[1], sample[2], 255];
            }
        }
        ColorSpace::YCbCr => {
            for (pixel, sample) in output.iter_mut().zip(samples) {
                *pixel = rgba(*sample, ColorSpace::YCbCr);
            }
        }
        _ => {
            for (pixel, sample) in output.iter_mut().zip(samples) {
                *pixel = rgba(*sample, space);
            }
        }
    }
}

#[inline(always)]
pub(super) fn rgba([a, b, c, d]: [u8; 4], space: ColorSpace) -> [u8; 4] {
    let [r, g, b] = match space {
        ColorSpace::Gray => [a; 3],
        ColorSpace::Rgb => [a, b, c],
        ColorSpace::YCbCr => ycc_to_rgb(a, b, c),
        ColorSpace::Cmyk | ColorSpace::Ycck => {
            let [cyan, magenta, yellow, black] = raw_cmyk([a, b, c, d], space);
            [cyan, magenta, yellow].map(|sample| multiply(sample, black))
        }
    };
    [r, g, b, 255]
}

#[inline(always)]
pub(super) fn raw_cmyk([a, b, c, d]: [u8; 4], space: ColorSpace) -> [u8; 4] {
    if matches!(space, ColorSpace::Ycck) {
        let [r, g, b] = ycc_to_rgb(a, b, c);
        [255 - r, 255 - g, 255 - b, d]
    } else {
        [a, b, c, d]
    }
}

#[inline(always)]
fn ycc_to_rgb(y: u8, cb: u8, cr: u8) -> [u8; 3] {
    let y = i32::from(y);
    let cb = i32::from(cb) - 128;
    let cr = i32::from(cr) - 128;
    let color = [
        y + descale(cr * 91_881, 16),
        y + descale(-cb * 22_554 - cr * 46_802, 16),
        y + descale(cb * 116_130, 16),
    ];
    color.map(|sample| sample.clamp(0, 255) as u8)
}

fn multiply(sample: u8, black: u8) -> u8 {
    ((u16::from(sample) * u16::from(black) + 127) / 255) as u8
}
