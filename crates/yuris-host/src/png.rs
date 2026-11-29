//! PNG transforms applied by the game image loaders after reading the header.

use std::io::{self, Cursor};

use image::codecs::png::PngDecoder;
use image::{DynamicImage, Limits};

use crate::bitmap::checked_image;
use crate::{Bitmap, Pixels, surface};

const SCREEN_GAMMA: f64 = 2.2f32 as f64;
const GAMMA_THRESHOLD: f64 = 0.05;

#[derive(Default)]
struct ColorInfo {
    gamma: Option<f64>,
    significant: Option<u8>,
    binary_palette_alpha: bool,
}

fn checksum(tag: &[u8; 4], data: &[u8]) -> [u8; 4] {
    let mut crc = u32::MAX;
    for &byte in tag.iter().chain(data) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    (!crc).to_be_bytes()
}

/// Reads the color chunks with the original loader's rules for repeated and
/// misplaced ones: the first valid chunk counts and later ones are skipped.
fn color_info(mut chunks: &[u8], kind: u8) -> io::Result<ColorInfo> {
    let mut info = ColorInfo::default();
    let mut palette = 0;
    let mut transparency = false;
    let mut srgb = false;
    while let Some((header, data)) = chunks.split_first_chunk::<8>() {
        let &[a, b, c, d, p, q, r, s] = header;
        let tag = [p, q, r, s];
        if &tag == b"IDAT" {
            break;
        }
        let size = u32::from_be_bytes([a, b, c, d]) as usize;
        let Some((chunk, crc)) = data.split_at_checked(size) else {
            break;
        };
        let Some((crc, remaining)) = crc.split_first_chunk::<4>() else {
            break;
        };
        chunks = remaining;
        if &tag == b"PLTE" {
            if kind == 3 && !size.is_multiple_of(3) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "PNG palette is not a list of RGB entries",
                ));
            }
            palette = size / 3;
        }
        if !matches!(
            (&tag, size),
            (b"gAMA", 4) | (b"sRGB", 1) | (b"sBIT", 1..=4) | (b"tRNS", 1..=256)
        ) || *crc != checksum(&tag, chunk)
        {
            continue;
        }
        match (&tag, chunk) {
            (b"gAMA", &[a, b, c, d]) => {
                let raw = u32::from_be_bytes([a, b, c, d]);
                if raw != 0
                    && if srgb {
                        (45_000..=46_000).contains(&raw)
                    } else {
                        info.gamma.is_none()
                    }
                {
                    info.gamma = Some(f64::from((f64::from(raw) / 100_000.0) as f32));
                }
            }
            (b"sRGB", &[0..=3]) => {
                srgb = true;
                info.gamma = Some(f64::from(0.45455f32));
            }
            (b"sBIT", values) if info.significant.is_none() => {
                let colors = if matches!(kind, 0 | 4) { 1 } else { 3 };
                let channels = colors + usize::from(matches!(kind, 4 | 6));
                let bits = &values[..colors.min(values.len())];
                if values.len() == channels && bits.iter().all(|&bit| (1..=16).contains(&bit)) {
                    info.significant = bits.iter().copied().max();
                }
            }
            (b"tRNS", values) if kind == 3 && !transparency && values.len() <= palette => {
                transparency = true;
                info.binary_palette_alpha = values.iter().all(|&value| matches!(value, 0 | 255));
            }
            _ => {}
        }
    }
    Ok(info)
}

fn gamma_product(kind: u8, info: &ColorInfo) -> Option<f64> {
    let product = info.gamma? * SCREEN_GAMMA;
    let distance = (product - 1.0).abs();
    let enabled = distance > GAMMA_THRESHOLD
        || matches!(kind, 4 | 6)
        || kind == 3 && (!info.binary_palette_alpha || distance >= GAMMA_THRESHOLD);
    enabled.then_some(product)
}

fn gamma8(product: f64) -> [u8; 256] {
    let exponent = 1.0 / product;
    std::array::from_fn(|i| (255.0 * (i as f64 / 255.0).powf(exponent) + 0.5) as u8)
}

fn gamma16(product: f64, shift: u8) -> [u8; 2048] {
    // The original strip-16 table finds the first output interval that
    // contains the quantized input. It rounds before discarding low bits.
    let size = 1usize << (16 - shift);
    let mut table = [255; 2048];
    let mut first = 0;
    for output in 0..=255 {
        let upper = (size as f64 * ((f64::from(output) + 0.5) / 256.0).powf(product)) as usize;
        let end = (upper + 1).min(size);
        table[first..end].fill(output);
        first = end;
    }
    table
}

fn strip_16(image: DynamicImage, product: Option<f64>, significant: u8) -> io::Result<Pixels> {
    let source = image.into_rgba16();
    let mut output = surface(source.width().into(), source.height().into(), [0; 4])?;
    let shift = 16u8.saturating_sub(significant).clamp(5, 8);
    let gamma = product.map(|product| gamma16(product, shift));
    for (dst, src) in output.pixels_mut().zip(source.pixels()) {
        let [red, green, blue, alpha] = src.0;
        let [red, green, blue] = [red, green, blue].map(|sample| match &gamma {
            Some(table) => table[usize::from(sample >> shift)],
            None => (sample >> 8) as u8,
        });
        dst.0 = [red, green, blue, (alpha >> 8) as u8];
    }
    Ok(output)
}

pub(crate) fn decode(bytes: &[u8], limits: Limits, version: u32) -> io::Result<Bitmap> {
    let decoder = PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(io::Error::other)?;
    // The decoder has validated the signature and the fixed-size IHDR.
    let (depth, kind) = (bytes[24], bytes[25]);
    let info = color_info(&bytes[33..], kind)?;
    let product = gamma_product(kind, &info);
    let image = checked_image(decoder)?;
    let mut pixels = if depth == 16 {
        strip_16(image, product, info.significant.unwrap_or(16))?
    } else {
        let mut output = image.into_rgba8();
        if let Some(product) = product {
            let table = gamma8(product);
            for pixel in output.pixels_mut() {
                for color in &mut pixel.0[..3] {
                    *color = table[usize::from(*color)];
                }
            }
        }
        output
    };
    let alpha = matches!(kind, 4 | 6);
    if version == 247 && !alpha {
        for pixel in pixels.pixels_mut() {
            pixel.0[3] = 255;
        }
    }
    Ok(Bitmap::with_native_alpha(pixels, alpha))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};

    fn png(
        width: u32,
        kind: ExtendedColorType,
        samples: &[u8],
        chunks: &[([u8; 4], &[u8])],
    ) -> Vec<u8> {
        let mut file = Vec::new();
        PngEncoder::new(&mut file)
            .write_image(samples, width, 1, kind)
            .unwrap();
        let mut metadata = Vec::new();
        for (tag, data) in chunks {
            metadata.extend((data.len() as u32).to_be_bytes());
            metadata.extend(tag);
            metadata.extend(*data);
            metadata.extend(checksum(tag, data));
        }
        file.splice(33..33, metadata);
        file
    }

    #[test]
    fn small_gamma_delta_checks_the_original_color_type() {
        let value = 45_000_u32.to_be_bytes();
        let gamma = [(*b"gAMA", value.as_slice())];
        let rgb = png(1, ExtendedColorType::Rgb8, &[23, 105, 201], &gamma);
        let rgba = png(1, ExtendedColorType::Rgba8, &[23, 105, 201, 128], &gamma);
        for version in [247, 290, 481, 500, 555] {
            let rgb = crate::decode_asset(&rgb, version).unwrap();
            let rgba = crate::decode_asset(&rgba, version).unwrap();
            assert_eq!(rgb.pixel((0, 0)), Some([23, 105, 201, 255]));
            assert_eq!(rgba.pixel((0, 0)), Some([22, 104, 201, 128]));
        }
    }

    #[test]
    fn gamma_is_applied_to_sixteen_bit_input_before_narrowing() {
        let samples = [0, 8224u16, 65_535].map(u16::to_ne_bytes).concat();
        let gamma = 100_000_u32.to_be_bytes();
        let file = png(3, ExtendedColorType::L16, &samples, &[(*b"gAMA", &gamma)]);
        let decoded = crate::decode_asset(&file, 555).unwrap();
        assert_eq!(decoded.pixel((0, 0)), Some([0, 0, 0, 255]));
        assert_eq!(decoded.pixel((1, 0)), Some([100, 100, 100, 255]));
        assert_eq!(decoded.pixel((2, 0)), Some([255, 255, 255, 255]));
    }

    #[test]
    fn transparent_color_key_has_no_native_alpha_flag() {
        let file = png(
            2,
            ExtendedColorType::L8,
            &[128, 201],
            &[(*b"tRNS", &[0, 128])],
        );
        let old = crate::decode_asset(&file, 247).unwrap();
        let new = crate::decode_asset(&file, 555).unwrap();
        assert!(!old.has_alpha());
        assert!(!new.has_alpha());
        assert_eq!(old.pixel((0, 0)), Some([128, 128, 128, 255]));
        assert_eq!(new.pixel((0, 0)), Some([128, 128, 128, 0]));
        assert_eq!(new.pixel((1, 0)), Some([201, 201, 201, 255]));
    }

    /// A one-row PNG with a stored zlib stream, for layouts the encoder does not write.
    fn raw_png(depth: u8, kind: u8, row: &[u8], chunks: &[([u8; 4], &[u8])]) -> Vec<u8> {
        let header = vec![0, 0, 0, 1, 0, 0, 0, 1, depth, kind, 0, 0, 0];
        let line = [&[0], row].concat();
        let (a, b) = line.iter().fold((1u32, 0u32), |(a, b), &byte| {
            let a = (a + u32::from(byte)) % 65_521;
            (a, (a + b) % 65_521)
        });
        let length = line.len() as u16;
        let mut stream = vec![0x78, 1, 1];
        stream.extend(length.to_le_bytes());
        stream.extend((!length).to_le_bytes());
        stream.extend(&line);
        stream.extend((b << 16 | a).to_be_bytes());
        let mut all: Vec<([u8; 4], &[u8])> = vec![(*b"IHDR", &header)];
        all.extend(chunks);
        all.extend([(*b"IDAT", &stream[..]), (*b"IEND", &[])]);
        let mut file = vec![137, 80, 78, 71, 13, 10, 26, 10];
        for (tag, data) in all {
            file.extend((data.len() as u32).to_be_bytes());
            file.extend(tag);
            file.extend(data);
            file.extend(checksum(&tag, data));
        }
        file
    }

    fn first(file: &[u8], version: u32) -> [u8; 4] {
        crate::decode_asset(file, version)
            .unwrap()
            .pixel((0, 0))
            .unwrap()
    }

    #[test]
    fn the_first_valid_color_chunk_wins() {
        let [low, high, close, upper, below, above, outside, zero] = [
            60_000u32, 100_000, 45_000, 46_000, 44_999, 46_001, 43_000, 0,
        ]
        .map(u32::to_be_bytes);
        let gray = |chunks: &[([u8; 4], &[u8])]| first(&raw_png(8, 0, &[100], chunks), 555)[0];
        let (gama, srgb, sbit) = (*b"gAMA", *b"sRGB", *b"sBIT");
        assert_eq!(gray(&[]), 100);
        assert_eq!(gray(&[(gama, &low)]), 125);
        assert_eq!(gray(&[(gama, &low), (gama, &high)]), 125);
        assert_eq!(gray(&[(gama, &zero), (gama, &high)]), 167);
        // Inside the threshold an opaque gray image keeps its samples.
        assert_eq!(gray(&[(gama, &close)]), 100);
        assert_eq!(gray(&[(gama, &outside)]), 95);
        // sRGB replaces an earlier gAMA, and only a close value replaces it.
        assert_eq!(gray(&[(gama, &low), (srgb, &[0])]), 100);
        assert_eq!(gray(&[(srgb, &[0]), (gama, &low)]), 100);
        assert_eq!(gray(&[(gama, &low), (srgb, &[4])]), 125);
        let rgba =
            |chunks: &[([u8; 4], &[u8])]| first(&raw_png(8, 6, &[100, 100, 100, 9], chunks), 555);
        assert_eq!(rgba(&[(srgb, &[0])]), [100, 100, 100, 9]);
        assert_eq!(rgba(&[(srgb, &[0]), (gama, &close)]), [99, 99, 99, 9]);
        assert_eq!(rgba(&[(srgb, &[0]), (gama, &upper)]), [101, 101, 101, 9]);
        assert_eq!(rgba(&[(srgb, &[0]), (gama, &below)]), [100, 100, 100, 9]);
        assert_eq!(rgba(&[(srgb, &[0]), (gama, &above)]), [100, 100, 100, 9]);
        // Products 1.023 and 0.97 lie inside the threshold, 1.056 outside.
        for (raw, value) in [(46_500u32, 100), (44_100, 100), (48_000, 105)] {
            assert_eq!(gray(&[(gama, &raw.to_be_bytes())]), value);
        }
        let mut broken = raw_png(8, 0, &[100], &[(gama, &low)]);
        broken[33 + 8 + 4] ^= 1;
        assert_eq!(first(&broken, 555)[0], 100);

        let wide = |chunks: &[([u8; 4], &[u8])]| {
            first(&raw_png(16, 0, &352u16.to_be_bytes(), chunks), 555)[0]
        };
        assert_eq!(wide(&[(gama, &high), (sbit, &[8])]), 21);
        assert_eq!(wide(&[(gama, &high), (sbit, &[8]), (sbit, &[10])]), 21);
        assert_eq!(wide(&[(gama, &high), (sbit, &[10])]), 23);
        assert_eq!(wide(&[(gama, &high), (sbit, &[8, 8, 8])]), 24);
    }

    #[test]
    fn sixteen_bit_samples_drop_their_low_byte() {
        let high = 100_000u32.to_be_bytes();
        let row: Vec<u8> = [352u16, 0x7fff, 0xfeff, 0x01ff]
            .into_iter()
            .flat_map(u16::to_be_bytes)
            .collect();
        let plain = first(&raw_png(16, 6, &row, &[]), 555);
        assert_eq!(plain, [1, 0x7f, 0xfe, 1]);
        // RGB takes the widest of its three significant bit counts.
        let rgb = |chunks: &[([u8; 4], &[u8])]| first(&raw_png(16, 2, &row[..6], chunks), 555)[0];
        let gama: ([u8; 4], &[u8]) = (*b"gAMA", &high);
        assert_eq!(rgb(&[gama, (*b"sBIT", &[8, 8, 8])]), 21);
        assert_eq!(rgb(&[gama, (*b"sBIT", &[8, 10, 8])]), 23);
        assert_eq!(rgb(&[gama, (*b"sBIT", &[8])]), 24);
    }

    #[test]
    fn indexed_gamma_depends_on_the_transparency_the_palette_accepts() {
        let gamma = 45_000u32.to_be_bytes();
        let gama: ([u8; 4], &[u8]) = (*b"gAMA", &gamma);
        let plte: ([u8; 4], &[u8]) = (*b"PLTE", &[201, 100, 60, 1, 2, 3]);
        let alpha = |values: &'static [u8]| (*b"tRNS", values);
        let color =
            |chunks: &[([u8; 4], &[u8])], version| first(&raw_png(8, 3, &[0], chunks), version);
        let table = |a| [201, 99, 59, a];
        let plain = |a| [201, 100, 60, a];
        assert_eq!(color(&[gama, plte], 555), table(255));
        assert_eq!(color(&[gama, plte, alpha(&[255, 0])], 555), plain(255));
        assert_eq!(color(&[gama, plte, alpha(&[0, 255])], 555), plain(0));
        assert_eq!(color(&[gama, plte, alpha(&[0, 255])], 290), plain(0));
        assert_eq!(color(&[gama, plte, alpha(&[0, 255])], 247), plain(255));
        assert_eq!(color(&[gama, plte, alpha(&[0, 128])], 555), table(0));
        // A repeated, early or oversized tRNS does not reach the loader.
        let repeated = [gama, plte, alpha(&[0, 255]), alpha(&[0, 128])];
        assert_eq!(color(&repeated, 555), plain(0));
        assert_eq!(color(&[gama, alpha(&[0, 255]), plte], 555), table(255));
        assert_eq!(color(&[gama, plte, alpha(&[0, 255, 0])], 555), table(255));
        let uneven = raw_png(8, 3, &[0], &[(*b"PLTE", &[1, 2, 3, 4])]);
        assert!(crate::decode_asset(&uneven, 555).is_err());
    }

    #[test]
    fn gray_with_alpha_marks_the_layer_and_takes_the_close_gamma() {
        let gamma = 45_000u32.to_be_bytes();
        let file = raw_png(8, 4, &[100, 77], &[(*b"gAMA", &gamma)]);
        for version in [247, 290, 555] {
            let bitmap = crate::decode_asset(&file, version).unwrap();
            assert!(bitmap.has_alpha());
            assert_eq!(bitmap.pixel((0, 0)), Some([99, 99, 99, 77]));
        }
    }
}
