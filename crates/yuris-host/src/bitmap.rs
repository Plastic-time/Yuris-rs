use std::io::{self, Cursor};
use std::path::Path;

use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::Bitmap;

pub use image::{Rgba as Pixel, RgbaImage as Pixels};

const MAX_SIDE: u32 = 8192;
const MAX_PIXEL_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;

pub fn image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["png", "bmp", "jpg", "jpeg", "gif", "webp"]
                .iter()
                .any(|candidate| ext.eq_ignore_ascii_case(candidate))
        })
}

pub fn image_signature(bytes: &[u8]) -> bool {
    format(bytes).is_some()
}

fn format(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [137, b'P', b'N', b'G', 13, 10, 26, 10, ..] => Some(ImageFormat::Png),
        [255, 216, 255, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(ImageFormat::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::WebP),
        [b'B', b'M', ..]
            if bytes.get(14..18).is_some_and(|size| {
                [12u32, 16, 40, 52, 56, 64, 108, 124]
                    .iter()
                    .any(|n| size == n.to_le_bytes())
            }) =>
        {
            Some(ImageFormat::Bmp)
        }
        _ => None,
    }
}

pub fn dimensions(width: i64, height: i64) -> io::Result<(u32, u32)> {
    if width == 0 || height == 0 {
        return Err(out_of_bounds(width, height));
    }
    extent(width, height)
}

/// Like [`dimensions`], for pixels in memory, where either side may be zero.
pub(crate) fn extent(width: i64, height: i64) -> io::Result<(u32, u32)> {
    if width < 0
        || height < 0
        || width > i64::from(MAX_SIDE)
        || height > i64::from(MAX_SIDE)
        || width
            .checked_mul(height)
            .and_then(|area| area.checked_mul(4))
            .is_none_or(|size| size as u64 > MAX_PIXEL_BYTES)
    {
        return Err(out_of_bounds(width, height));
    }
    Ok((width as u32, height as u32))
}

fn out_of_bounds(width: i64, height: i64) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "image dimensions {width}x{height} exceed the 8192-pixel side or 64 MiB RGBA limit"
        ),
    )
}

pub fn decode(bytes: &[u8]) -> io::Result<Pixels> {
    decode_pixels(bytes, checked_format(bytes)?, None)
}

/// Decodes a game asset using the engine's scanline layout.
pub fn decode_asset(bytes: &[u8], version: u32) -> io::Result<Bitmap> {
    let format = checked_format(bytes)?;
    if format == ImageFormat::Png {
        return crate::png::decode(bytes, image_limits(), version);
    }
    if format == ImageFormat::Bmp
        && let Some(bitmap) = decode_bitmap_info(bytes)?
    {
        return Ok(bitmap);
    }
    decode_pixels(bytes, format, Some(version)).map(Bitmap::from)
}

fn checked_format(bytes: &[u8]) -> io::Result<ImageFormat> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "image file exceeds 64 MiB",
        ));
    }
    format(bytes)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unknown image signature"))
}

fn decode_pixels(bytes: &[u8], format: ImageFormat, version: Option<u32>) -> io::Result<Pixels> {
    if format == ImageFormat::Jpeg {
        return crate::jpeg::decode(bytes, version);
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(image_limits());
    let decoder = reader.into_decoder().map_err(io::Error::other)?;
    Ok(checked_image(decoder)?.into_rgba8())
}

fn image_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_PIXEL_BYTES * 2);
    limits
}

pub(crate) fn checked_image(decoder: impl ImageDecoder) -> io::Result<DynamicImage> {
    let (width, height) = decoder.dimensions();
    dimensions(width.into(), height.into())?;
    if decoder.total_bytes() > MAX_PIXEL_BYTES * 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "native image pixels exceed 128 MiB",
        ));
    }
    DynamicImage::from_decoder(decoder).map_err(io::Error::other)
}

fn decode_bitmap_info(bytes: &[u8]) -> io::Result<Option<Bitmap>> {
    let Some(header) = bytes.get(..54) else {
        return Ok(None);
    };
    let info_bytes = u32::from_le_bytes(header[14..18].try_into().unwrap()) as usize;
    if info_bytes < 40 {
        return Ok(None);
    }
    let width = i32::from_le_bytes(header[18..22].try_into().unwrap());
    let height = i32::from_le_bytes(header[22..26].try_into().unwrap());
    if height < 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "game BMP reader takes no top-down rows",
        ));
    }
    let (width, height) = dimensions(width.into(), height.into())?;
    let depth = u16::from_le_bytes(header[28..30].try_into().unwrap());
    match depth {
        1 | 4 | 8 | 24 => return Ok(None),
        32 => {}
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("game BMP has no {depth}-bit pixel reader"),
            ));
        }
    }
    let offset = u32::from_le_bytes(header[10..14].try_into().unwrap()) as usize;
    let planes = u16::from_le_bytes(header[26..28].try_into().unwrap());
    let compression = u32::from_le_bytes(header[30..34].try_into().unwrap());
    if offset < 14 + info_bytes || planes != 1 || !matches!(compression, 0 | 3 | 6) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid 32-bit BMP header",
        ));
    }
    let row_bytes = width as usize * 4;
    let source = bytes
        .get(offset..)
        .and_then(|data| data.get(..height as usize * row_bytes))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "truncated 32-bit BMP rows"))?;
    let mut pixels = surface(width.into(), height.into(), [0; 4])?;
    // The game reads positive-height rows as BGRA, including the fourth byte
    // in BI_RGB and in files that provide separate bitfield masks.
    for (source, target) in source
        .chunks_exact(row_bytes)
        .rev()
        .zip(pixels.as_mut().chunks_exact_mut(row_bytes))
    {
        for (&[blue, green, red, alpha], pixel) in source
            .as_chunks::<4>()
            .0
            .iter()
            .zip(target.as_chunks_mut::<4>().0)
        {
            *pixel = [red, green, blue, alpha];
        }
    }
    Ok(Some(Bitmap::with_native_alpha(pixels, true)))
}

pub fn surface(width: i64, height: i64, color: [u8; 4]) -> io::Result<Pixels> {
    let (width, height) = extent(width, height)?;
    // The system hands out cleared memory without a pass over it.
    if color == [0; 4] {
        return Ok(Pixels::new(width, height));
    }
    let size = width as usize * height as usize;
    let pixels = vec![color; size].into_flattened();
    Pixels::from_raw(width, height, pixels)
        .ok_or_else(|| io::Error::other("surface size overflows"))
}

pub fn resize(image: &Pixels, width: i64, height: i64, smooth: bool) -> io::Result<Pixels> {
    let (width, height) = dimensions(width, height)?;
    let filter = if smooth {
        FilterType::Triangle
    } else {
        FilterType::Nearest
    };
    Ok(imageops::resize(image, width, height, filter))
}

pub fn crop(image: &Pixels, x: i64, y: i64, width: i64, height: i64) -> io::Result<Pixels> {
    let mut result = surface(width, height, [0; 4])?;
    let src = crate::Rect::new(x, y, width, height).intersect(crate::Rect::image(image));
    for sy in src.top..src.bottom {
        for sx in src.left..src.right {
            result.put_pixel(
                (sx - x) as u32,
                (sy - y) as u32,
                *image.get_pixel(sx as u32, sy as u32),
            );
        }
    }
    Ok(result)
}

pub fn save_png(path: &Path, pixels: &Pixels) -> io::Result<()> {
    pixels
        .save_with_format(path, ImageFormat::Png)
        .map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(image: Pixels, format: ImageFormat) -> Vec<u8> {
        let image = DynamicImage::ImageRgba8(image);
        let image = if format == ImageFormat::Jpeg {
            DynamicImage::ImageRgb8(image.into_rgb8())
        } else {
            image
        };
        let mut file = Cursor::new(Vec::new());
        image.write_to(&mut file, format).unwrap();
        file.into_inner()
    }

    #[test]
    fn decodes_supported_signatures_and_rejects_truncated_payloads() {
        let rgba = surface(3, 2, [228, 154, 91, 137]).unwrap();
        for format in [
            ImageFormat::Png,
            ImageFormat::Bmp,
            ImageFormat::Gif,
            ImageFormat::Jpeg,
            ImageFormat::WebP,
        ] {
            let file = encode(rgba.clone(), format);
            assert!(image_signature(&file), "{format:?}");
            let decoded = decode(&file).unwrap();
            assert_eq!(decoded.dimensions(), (3, 2));
            if matches!(format, ImageFormat::Png | ImageFormat::WebP) {
                assert_eq!(decoded, rgba);
            }
            assert!(decode(&file[..file.len().min(18)]).is_err(), "{format:?}");
            assert!(
                decode(&encode(Pixels::new(MAX_SIDE + 1, 1), format)).is_err(),
                "{format:?}"
            );
        }
        assert!(decode(b"not an image").is_err());
    }

    #[test]
    fn crop_pads_outside_the_image_and_keeps_hidden_rgb() {
        let original = surface(1, 1, [32, 64, 96, 0]).unwrap();
        let cut = crop(&original, -1, 0, 2, 1).unwrap();
        assert_eq!(cut.get_pixel(0, 0).0, [0; 4]);
        assert_eq!(cut.get_pixel(1, 0).0, [32, 64, 96, 0]);
    }

    #[test]
    fn rejects_over_limit_dimensions_from_a_gif_header() {
        let gif = |width: u16, height: u16| {
            let mut bytes = b"GIF89a".to_vec();
            bytes.extend(width.to_le_bytes());
            bytes.extend(height.to_le_bytes());
            bytes.extend([0, 0, 0, b';']);
            bytes
        };
        assert!(decode(&gif(8193, 2)).is_err());
        assert!(decode(&gif(8192, 8192)).is_err());
        assert!(surface(i64::MAX, 2, [0; 4]).is_err());
        assert_eq!(surface(1, 0, [0; 4]).unwrap().dimensions(), (1, 0));
        assert!(surface(0, i64::from(MAX_SIDE) + 1, [0; 4]).is_err());
        assert!(surface(-1, 0, [0; 4]).is_err());
        assert!(surface(0, -1, [0; 4]).is_err());
        assert!(dimensions(1, 0).is_err());
    }

    #[test]
    fn rejects_an_rgba_area_over_64_mib_within_the_side_limit() {
        assert!(dimensions(4096, 4096).is_ok());
        assert!(dimensions(8192, 2048).is_ok());
        for (width, height) in [(4097, 4096), (8192, 2049)] {
            let error = dimensions(width, height).unwrap_err();
            assert!(error.to_string().contains("64 MiB RGBA"), "{error}");
        }
        // A BMP header that claims 4097x4096 stops at the area check
        // before any pixel buffer is allocated.
        let mut bmp = encode(Pixels::new(1, 1), ImageFormat::Bmp);
        bmp[18..22].copy_from_slice(&4097i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&4096i32.to_le_bytes());
        let error = decode(&bmp).unwrap_err();
        assert!(error.to_string().contains("64 MiB RGBA"), "{error}");
    }

    #[test]
    fn game_bmp_reads_the_fourth_byte_of_unmasked_32_bit_rows() {
        let mut bmp = [0; 62];
        bmp[0..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&62u32.to_le_bytes());
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&1u32.to_le_bytes());
        bmp[22..26].copy_from_slice(&2u32.to_le_bytes());
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        bmp[28..30].copy_from_slice(&32u16.to_le_bytes());
        bmp[54..].copy_from_slice(&[20, 30, 40, 0, 5, 15, 25, 128]);
        for version in [247, 290, 481, 500, 555] {
            let bitmap = decode_asset(&bmp, version).unwrap();
            assert_eq!(bitmap.pixel((0, 0)), Some([25, 15, 5, 128]));
            assert_eq!(bitmap.pixel((0, 1)), Some([40, 30, 20, 0]));
            assert!(bitmap.has_alpha());
            assert!(decode_asset(&bmp[..61], version).is_err());
        }
        bmp[22..26].copy_from_slice(&(-2i32).to_le_bytes());
        let error = decode_asset(&bmp, 555).err().unwrap();
        assert!(error.to_string().contains("top-down"), "{error}");
        bmp[22..26].copy_from_slice(&2i32.to_le_bytes());

        // The pixel offset is followed, past whatever lies before it.
        let mut shifted = bmp.to_vec();
        shifted.splice(54..54, [0xaa; 4]);
        shifted[10] = 58;
        let bitmap = decode_asset(&shifted, 555).unwrap();
        assert_eq!(bitmap.pixel((0, 1)), Some([40, 30, 20, 0]));
        // The masks of BI_BITFIELDS and BI_ALPHABITFIELDS are not applied.
        for compression in [3, 6] {
            let mut masked = bmp;
            masked[30] = compression;
            let bitmap = decode_asset(&masked, 555).unwrap();
            assert_eq!(bitmap.pixel((0, 1)), Some([40, 30, 20, 0]));
        }
        // The alpha mark does not depend on the stored bytes.
        let mut filled = bmp;
        for alpha in filled[54..].iter_mut().skip(3).step_by(4) {
            *alpha = 255;
        }
        assert!(decode_asset(&filled, 555).unwrap().has_alpha());
        // A shorter OS/2 header is read by the general decoder or not at all.
        let mut short = bmp;
        short[14] = 12;
        assert!(decode_asset(&short, 555).is_err());
        // Offset, planes, compression and depth outside the reader's range.
        for (at, value) in [(10, 53), (26, 2), (30, 1), (28, 16)] {
            let mut invalid = bmp;
            invalid[at] = value;
            assert!(decode_asset(&invalid, 555).is_err(), "{at} {value}");
        }
    }
}
