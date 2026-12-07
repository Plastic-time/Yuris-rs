//! Baseline JPEG encoding as the engine's FILEACT writer produces it.
//!
//! The writer (Drapri `0x43e4fc`) hands RGB rows to the IJG libjpeg 6b it
//! links statically and keeps the library defaults apart from the quality:
//! JFIF 1.01 without density, one Cb and one Cr sample per 2x2 pixels, the
//! standard tables scaled by `jpeg_set_quality(quality, TRUE)`, the accurate
//! integer DCT and the standard Huffman tables. Current CPUs run the linked
//! SIMD extension's SSE2 routines instead. Their color conversion uses the C
//! code's constants. A model of their reciprocal quantization (`0x4ae3b0`)
//! equals the C division for every coefficient that 8-bit samples produce.
//! The SSE2 DCT and downsampling were not checked against the C code. This
//! follows the C code, which reproduces the native 3x2 sample.

use std::io;

use super::{ZIGZAG, invalid, storage};

/// Annex K quantization tables in natural order.
const QUANTIZATION: [[u16; 64]; 2] = [
    [
        16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69,
        56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81,
        104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
    ],
    [
        17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99,
        99, 47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
        99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    ],
];

const DC_SYMBOLS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

/// Annex K Huffman tables as DHT payloads: class and slot, counts, symbols.
const HUFFMAN: [(u8, [u8; 16], &[u8]); 4] = [
    (
        0x00,
        [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0],
        &DC_SYMBOLS,
    ),
    (
        0x10,
        [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d],
        &[
            0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51,
            0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1,
            0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18,
            0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39,
            0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57,
            0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75,
            0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92,
            0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
            0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
            0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8,
            0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2,
            0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
        ],
    ),
    (
        0x01,
        [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0],
        &DC_SYMBOLS,
    ),
    (
        0x11,
        [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77],
        &[
            0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07,
            0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09,
            0x23, 0x33, 0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25,
            0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38,
            0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56,
            0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74,
            0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
            0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
            0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba,
            0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6,
            0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2,
            0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
        ],
    ),
];

/// libjpeg rejects sides above this (`JPEG_MAX_DIMENSION`).
const MAX_SIDE: u32 = 65500;

/// Codes and lengths by symbol, as `jpeg_make_c_derived_tbl` assigns them.
struct Codes([(u16, u8); 256]);

impl Codes {
    fn new(counts: &[u8; 16], symbols: &[u8]) -> Self {
        let mut codes = [(0, 0); 256];
        let mut code = 0u16;
        let mut symbols = symbols.iter();
        for (length, &count) in (1..).zip(counts) {
            for _ in 0..count {
                if let Some(&symbol) = symbols.next() {
                    codes[usize::from(symbol)] = (code, length);
                }
                code += 1;
            }
            code <<= 1;
        }
        Self(codes)
    }
}

struct Entropy {
    output: Vec<u8>,
    bits: u32,
    count: u32,
}

impl Entropy {
    /// Appends `size` low bits of `value`, stuffing a zero after each 0xff.
    fn put(&mut self, value: u32, size: u8) {
        let size = u32::from(size);
        self.bits = (self.bits << size) | (value & ((1 << size) - 1));
        self.count += size;
        while self.count >= 8 {
            self.count -= 8;
            let byte = (self.bits >> self.count) as u8;
            self.output.push(byte);
            if byte == 0xff {
                self.output.push(0);
            }
        }
        self.bits &= (1 << self.count) - 1;
    }

    fn code(&mut self, codes: &Codes, symbol: u8) {
        let (code, length) = codes.0[usize::from(symbol)];
        self.put(code.into(), length);
    }

    /// The magnitude category and the bits that follow it: a negative value
    /// is sent as its one's complement.
    fn coefficient(value: i32) -> (u8, u32) {
        let size = (u32::BITS - value.unsigned_abs().leading_zeros()) as u8;
        let bits = if value < 0 { value - 1 } else { value };
        (size, bits as u32)
    }

    /// One block in natural order, with the previous DC of its component.
    fn block(&mut self, block: &[i32; 64], previous: i32, dc: &Codes, ac: &Codes) {
        let (size, bits) = Self::coefficient(block[0] - previous);
        self.code(dc, size);
        self.put(bits, size);
        let mut run = 0u8;
        for &index in &ZIGZAG[1..] {
            let value = block[index];
            if value == 0 {
                run += 1;
                continue;
            }
            while run > 15 {
                self.code(ac, 0xf0);
                run -= 16;
            }
            let (size, bits) = Self::coefficient(value);
            self.code(ac, (run << 4) | size);
            self.put(bits, size);
            run = 0;
        }
        if run > 0 {
            self.code(ac, 0);
        }
    }
}

/// `jpeg_fdct_islow`: rows, then columns, leaving the result scaled by 8.
fn forward_dct(data: &mut [i32; 64]) {
    const CONST_BITS: u32 = 13;
    const PASS1_BITS: u32 = 2;
    fn descale(value: i32, shift: u32) -> i32 {
        (value + (1 << (shift - 1))) >> shift
    }
    for (pass, (stride, step)) in [(1, 8), (8, 1)].into_iter().enumerate() {
        let shift = if pass == 0 {
            CONST_BITS - PASS1_BITS
        } else {
            CONST_BITS + PASS1_BITS
        };
        for line in 0..8 {
            let at = |k: usize| line * step + k * stride;
            let d: [i32; 8] = std::array::from_fn(|k| data[at(k)]);
            let tmp0 = d[0] + d[7];
            let tmp7 = d[0] - d[7];
            let tmp1 = d[1] + d[6];
            let tmp6 = d[1] - d[6];
            let tmp2 = d[2] + d[5];
            let tmp5 = d[2] - d[5];
            let tmp3 = d[3] + d[4];
            let tmp4 = d[3] - d[4];
            let tmp10 = tmp0 + tmp3;
            let tmp13 = tmp0 - tmp3;
            let tmp11 = tmp1 + tmp2;
            let tmp12 = tmp1 - tmp2;
            if pass == 0 {
                data[at(0)] = (tmp10 + tmp11) << PASS1_BITS;
                data[at(4)] = (tmp10 - tmp11) << PASS1_BITS;
            } else {
                data[at(0)] = descale(tmp10 + tmp11, PASS1_BITS);
                data[at(4)] = descale(tmp10 - tmp11, PASS1_BITS);
            }
            let z1 = (tmp12 + tmp13) * 4433;
            data[at(2)] = descale(z1 + tmp13 * 6270, shift);
            data[at(6)] = descale(z1 - tmp12 * 15137, shift);
            let z1 = tmp4 + tmp7;
            let z2 = tmp5 + tmp6;
            let z3 = tmp4 + tmp6;
            let z4 = tmp5 + tmp7;
            let z5 = (z3 + z4) * 9633;
            let z1 = z1 * -7373;
            let z2 = z2 * -20995;
            let z3 = z3 * -16069 + z5;
            let z4 = z4 * -3196 + z5;
            data[at(7)] = descale(tmp4 * 2446 + z1 + z3, shift);
            data[at(5)] = descale(tmp5 * 16819 + z2 + z4, shift);
            data[at(3)] = descale(tmp6 * 25172 + z2 + z3, shift);
            data[at(1)] = descale(tmp7 * 12299 + z1 + z4, shift);
        }
    }
}

/// `rgb_ycc_convert`'s fixed-point formulas, with its rounding constants.
fn ycc([red, green, blue]: [u8; 3]) -> [u8; 3] {
    let [r, g, b] = [red, green, blue].map(i32::from);
    [
        (19595 * r + 38470 * g + 7471 * b + 0x8000) >> 16,
        (-11059 * r - 21709 * g + 32768 * b + 0x807fff) >> 16,
        (32768 * r - 27439 * g - 5329 * b + 0x807fff) >> 16,
    ]
    .map(|value| value as u8)
}

/// Samples of one plane, `width` per row, padded to whole blocks.
struct Plane {
    samples: Vec<u8>,
    width: usize,
}

impl Plane {
    fn new(width: usize, rows: usize) -> io::Result<Self> {
        Ok(Self {
            samples: storage(width * rows, 0)?,
            width,
        })
    }

    fn row_mut(&mut self, row: usize) -> &mut [u8] {
        &mut self.samples[row * self.width..][..self.width]
    }

    /// The block at block `row` and `column`, centered, transformed and
    /// quantized like `forward_DCT`.
    fn block(&self, row: usize, column: usize, divisors: &[i32; 64]) -> [i32; 64] {
        let mut data: [i32; 64] = std::array::from_fn(|index| {
            let y = row * 8 + index / 8;
            i32::from(self.samples[y * self.width + column * 8 + index % 8]) - 128
        });
        forward_dct(&mut data);
        for (value, &divisor) in data.iter_mut().zip(divisors) {
            let magnitude = (value.abs() + divisor / 2) / divisor;
            *value = if *value < 0 { -magnitude } else { magnitude };
        }
        data
    }
}

fn segment(output: &mut Vec<u8>, marker: u8, parts: &[&[u8]]) {
    let length = 2 + parts.iter().map(|part| part.len()).sum::<usize>();
    output.extend([0xff, marker]);
    output.extend((length as u16).to_be_bytes());
    for part in parts {
        output.extend_from_slice(part);
    }
}

/// Encodes `width * height` RGBA pixels, ignoring alpha, at `quality`
/// (clamped to 1..=100 like `jpeg_quality_scaling`).
pub(crate) fn encode(rgba: &[u8], width: u32, height: u32, quality: u8) -> io::Result<Vec<u8>> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(invalid("export size is outside libjpeg's limits"));
    }
    let (width, height) = (width as usize, height as usize);
    if rgba.len() != width * height * 4 {
        return Err(invalid("export pixels do not match the size"));
    }
    let quality = u32::from(quality.clamp(1, 100));
    let scale = if quality < 50 {
        5000 / quality
    } else {
        200 - quality * 2
    };
    let tables = QUANTIZATION
        .map(|table| table.map(|base| ((u32::from(base) * scale + 50) / 100).clamp(1, 255) as u8));
    let divisors = tables.map(|table| table.map(|value| i32::from(value) * 8));

    let mut output = vec![0xff, 0xd8];
    segment(
        &mut output,
        0xe0,
        &[b"JFIF\0", &[1, 1, 0, 0, 1, 0, 1, 0, 0]],
    );
    for (slot, table) in (0..).zip(&tables) {
        let zigzag = ZIGZAG.map(|index| table[index]);
        segment(&mut output, 0xdb, &[&[slot], &zigzag]);
    }
    let [height_hi, height_lo] = (height as u16).to_be_bytes();
    let [width_hi, width_lo] = (width as u16).to_be_bytes();
    segment(
        &mut output,
        0xc0,
        &[&[
            8, height_hi, height_lo, width_hi, width_lo, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1,
        ]],
    );
    for (slot, counts, symbols) in &HUFFMAN {
        segment(&mut output, 0xc4, &[&[*slot], counts, symbols]);
    }
    segment(
        &mut output,
        0xda,
        &[&[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]],
    );
    let [dc_luma, ac_luma, dc_chroma, ac_chroma] =
        HUFFMAN.map(|(_, counts, symbols)| Codes::new(&counts, symbols));

    // Luma has 2x2 blocks per 16x16 MCU and chroma one block each.
    let luma_columns = width.div_ceil(8);
    let luma_rows = height.div_ceil(8);
    let mcu_columns = width.div_ceil(16);
    let chroma_rows = height.div_ceil(2);
    let luma_width = luma_columns * 8;
    let chroma_width = mcu_columns * 8;
    let mut converted = [
        storage(chroma_width * 2, [0u8; 3])?,
        storage(chroma_width * 2, [0; 3])?,
    ];
    let mut luma = Plane::new(luma_width, 16)?;
    let mut chroma = [Plane::new(chroma_width, 8)?, Plane::new(chroma_width, 8)?];
    let mut entropy = Entropy {
        output,
        bits: 0,
        count: 0,
    };
    let mut previous = [0; 3];
    for mcu_row in 0..height.div_ceil(16) {
        for pair in 0..8 {
            for (offset, row) in converted.iter_mut().enumerate() {
                // Rows below the image repeat its last row.
                let source = (mcu_row * 16 + pair * 2 + offset).min(height - 1);
                let pixels = &rgba[source * width * 4..][..width * 4];
                for (cell, pixel) in row.iter_mut().zip(pixels.as_chunks::<4>().0) {
                    *cell = ycc([pixel[0], pixel[1], pixel[2]]);
                }
                // Columns right of the image repeat its last column.
                let last = row[width - 1];
                row[width..].fill(last);
                let luma_row = luma.row_mut(pair * 2 + offset);
                for (sample, cell) in luma_row.iter_mut().zip(row.iter()) {
                    *sample = cell[0];
                }
            }
            for (component, plane) in chroma.iter_mut().enumerate() {
                if mcu_row * 8 + pair < chroma_rows {
                    let [upper, lower] = &converted;
                    let row = plane.row_mut(pair);
                    for (column, sample) in row.iter_mut().enumerate() {
                        let sum: u32 = [&upper[column * 2..], &lower[column * 2..]]
                            .iter()
                            .flat_map(|cells| &cells[..2])
                            .map(|cell| u32::from(cell[component + 1]))
                            .sum();
                        // h2v2_downsample alternates the rounding bias 1, 2.
                        *sample = ((sum + 1 + (column as u32 & 1)) >> 2) as u8;
                    }
                } else {
                    // Below the image, downsampled rows repeat the last one.
                    plane.samples.copy_within(
                        (pair - 1) * chroma_width..pair * chroma_width,
                        pair * chroma_width,
                    );
                }
            }
        }
        for mcu_column in 0..mcu_columns {
            for (row, column) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let block_column = mcu_column * 2 + column;
                if block_column < luma_columns && mcu_row * 2 + row < luma_rows {
                    let block = luma.block(row, block_column, &divisors[0]);
                    entropy.block(&block, previous[0], &dc_luma, &ac_luma);
                    previous[0] = block[0];
                } else {
                    // A block outside the image repeats the previous DC with
                    // no AC, as compress_data fills dummy blocks.
                    let mut dummy = [0; 64];
                    dummy[0] = previous[0];
                    entropy.block(&dummy, previous[0], &dc_luma, &ac_luma);
                }
            }
            for (component, plane) in chroma.iter().enumerate() {
                let block = plane.block(0, mcu_column, &divisors[1]);
                entropy.block(&block, previous[component + 1], &dc_chroma, &ac_chroma);
                previous[component + 1] = block[0];
            }
        }
    }
    // finish_pass_huff pads the last byte with one bits.
    entropy.put(0x7f, 7);
    let mut output = entropy.output;
    output.extend([0xff, 0xd9]);
    Ok(output)
}
