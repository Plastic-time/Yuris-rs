use std::io::{self, Write};

use image::codecs::{bmp::BmpEncoder, jpeg::JpegEncoder, png, webp::WebPEncoder};
use image::{ExtendedColorType, ImageEncoder};
use yuris_core::vm::ImageFormat;

use crate::{Bitmap, dimensions, surface};

/// Encode the bitmap's stored cells, without its clip, position or effects.
/// PNG makes opaque alpha bytes explicit in the bitmap. BMP and JPEG
/// discard alpha. WebP keeps the native writer's stored fourth byte.
/// All WebP settings use lossless encoding; lossy compression is unavailable.
pub fn export_image(
    mut output: impl Write,
    bitmap: &mut Bitmap,
    format: ImageFormat,
    setting: u8,
) -> io::Result<()> {
    let (width, height) = bitmap.size();
    let (width, height) = dimensions(width, height)?;
    // The native PNG DLL always writes RGBA. For an opaque bitmap it
    // materializes alpha 255 in the caller's stored cells before writing.
    if format == ImageFormat::Png
        && !bitmap.has_alpha()
        && let Bitmap::Image { pixels, .. } = bitmap
    {
        let pixels = std::sync::Arc::make_mut(pixels);
        let logical = pixels
            .as_mut()
            .get_mut(..width as usize * height as usize * 4)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "export image backing length")
            })?;
        for pixel in logical.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
    }
    let filled;
    let pixels = match &*bitmap {
        Bitmap::Image { pixels, .. } => pixels.as_ref(),
        Bitmap::Solid { color, .. } => {
            filled = surface(width.into(), height.into(), *color)?;
            &filled
        }
    };
    let rgb;
    let logical = pixels
        .as_raw()
        .get(..width as usize * height as usize * 4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "export image backing length"))?;
    let (bytes, color) = if matches!(format, ImageFormat::Png | ImageFormat::WebP) {
        (logical, ExtendedColorType::Rgba8)
    } else {
        rgb = logical
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect::<Vec<_>>();
        (rgb.as_slice(), ExtendedColorType::Rgb8)
    };
    match format {
        ImageFormat::Bmp => BmpEncoder::new(&mut output).encode(bytes, width, height, color),
        ImageFormat::Png => png::PngEncoder::new_with_quality(
            output,
            png::CompressionType::Level(setting.min(9)),
            png::FilterType::Adaptive,
        )
        .write_image(bytes, width, height, color),
        ImageFormat::Jpeg => JpegEncoder::new_with_quality(output, setting.clamp(1, 100))
            .encode(bytes, width, height, color),
        ImageFormat::WebP => {
            WebPEncoder::new_lossless(output).write_image(bytes, width, height, color)
        }
    }
    .map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Pixel, Pixels};

    #[test]
    fn lossless_exports_keep_colors_and_use_the_native_alpha_selection() {
        let pixels = Pixels::from_fn(3, 2, |x, y| {
            Pixel([
                (x * 83 + y * 17) as u8,
                (x * 43) as u8,
                (y * 103) as u8,
                (x * 60) as u8,
            ])
        });
        for alpha in [false, true] {
            for (format, setting) in [
                (ImageFormat::Bmp, 0),
                (ImageFormat::Png, 0),
                (ImageFormat::Png, 9),
                (ImageFormat::WebP, 101),
            ] {
                let mut bitmap = Bitmap::with_native_alpha(pixels.clone(), alpha);
                let mut bytes = Vec::new();
                export_image(&mut bytes, &mut bitmap, format, setting).unwrap();
                let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
                assert_eq!(decoded.dimensions(), (3, 2));
                for (source, got) in pixels.pixels().zip(decoded.pixels()) {
                    assert_eq!(&source.0[..3], &got.0[..3], "{format:?}");
                    let keeps_alpha =
                        format == ImageFormat::WebP || format == ImageFormat::Png && alpha;
                    assert_eq!(got[3], if keeps_alpha { source[3] } else { 255 });
                }
                if format == ImageFormat::Bmp {
                    assert_eq!(&bytes[28..30], &24u16.to_le_bytes());
                    assert_eq!(&bytes[10..14], &54u32.to_le_bytes());
                }
            }
        }
    }

    #[test]
    fn exports_use_only_the_logical_image_in_a_retained_allocation() {
        let backing = [17, 53, 107, 91].repeat(16);
        let pixels = Pixels::from_raw(2, 2, backing).unwrap();
        for alpha in [false, true] {
            for format in [
                ImageFormat::Bmp,
                ImageFormat::Png,
                ImageFormat::Jpeg,
                ImageFormat::WebP,
            ] {
                let mut bitmap = Bitmap::with_native_alpha(pixels.clone(), alpha);
                let mut output = Vec::new();
                export_image(&mut output, &mut bitmap, format, 90).unwrap();
                let decoded = image::load_from_memory(&output).unwrap().to_rgba8();
                assert_eq!(decoded.dimensions(), (2, 2));
                if format == ImageFormat::Png && !alpha {
                    let Bitmap::Image { pixels, .. } = &bitmap else {
                        unreachable!()
                    };
                    assert!(
                        pixels.as_raw()[16..]
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .all(|pixel| pixel[3] == 91)
                    );
                }
                if format != ImageFormat::Jpeg {
                    for pixel in decoded.pixels() {
                        assert_eq!(&pixel.0[..3], &[17, 53, 107]);
                        let expected_alpha =
                            if format == ImageFormat::WebP || format == ImageFormat::Png && alpha {
                                91
                            } else {
                                255
                            };
                        assert_eq!(pixel[3], expected_alpha);
                    }
                }
            }
        }
    }

    #[test]
    fn jpeg_quality_changes_the_file_and_webp_quality_uses_lossless_fallback() {
        let mut bitmap = Bitmap::with_native_alpha(
            Pixels::from_fn(32, 32, |x, y| {
                Pixel([
                    (x * 29 + y * 11) as u8,
                    (x * 13 + y * 31) as u8,
                    (x * y) as u8,
                    0,
                ])
            }),
            true,
        );
        let mut low = Vec::new();
        let mut high = Vec::new();
        export_image(&mut low, &mut bitmap, ImageFormat::Jpeg, 1).unwrap();
        export_image(&mut high, &mut bitmap, ImageFormat::Jpeg, 100).unwrap();
        assert!(high.len() > low.len());
        assert_eq!(image::load_from_memory(&high).unwrap().width(), 32);
        let mut uncompressed = Vec::new();
        let mut compressed = Vec::new();
        export_image(&mut uncompressed, &mut bitmap, ImageFormat::Png, 0).unwrap();
        export_image(&mut compressed, &mut bitmap, ImageFormat::Png, 9).unwrap();
        assert!(uncompressed.len() > compressed.len());
        for quality in [0, 90, 100] {
            let mut bytes = Vec::new();
            export_image(&mut bytes, &mut bitmap, ImageFormat::WebP, quality).unwrap();
            assert!(bytes.windows(4).any(|bytes| bytes == b"VP8L"));
            let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
            let Bitmap::Image { pixels, .. } = &bitmap else {
                unreachable!()
            };
            assert_eq!(decoded.as_raw(), pixels.as_raw());
        }
    }
}

#[cfg(test)]
#[test]
fn png_export_materializes_opaque_alpha_in_the_source() {
    let pixels = crate::Pixels::from_raw(2, 1, vec![17, 53, 107, 37, 83, 143, 197, 91]).unwrap();
    let mut bitmap = Bitmap::with_native_alpha(pixels, false);
    let mut png = Vec::new();
    export_image(&mut png, &mut bitmap, ImageFormat::Png, 5).unwrap();
    assert_eq!(
        png[25], 6,
        "native PNG output is RGBA even for an opaque bitmap"
    );
    let Bitmap::Image { pixels, .. } = &bitmap else {
        unreachable!()
    };
    assert_eq!(pixels.as_raw(), &[17, 53, 107, 255, 83, 143, 197, 255]);
    assert!(!bitmap.has_alpha());
    let mut webp = Vec::new();
    export_image(&mut webp, &mut bitmap, ImageFormat::WebP, 101).unwrap();
    assert_eq!(
        image::load_from_memory(&webp).unwrap().to_rgba8().as_raw(),
        &[17, 53, 107, 255, 83, 143, 197, 255]
    );
}
