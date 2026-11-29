use std::io;

use crate::{Bitmap, Pixel, Pixels, Rect};

#[derive(Clone, Copy)]
pub enum PixelEffect {
    Saido(u16),
    Meido([u8; 3]),
    Akarusa(u16),
    Gradation { start: i32, end: i32 },
    Mosaic { size: u16, bottom_up: bool },
    Blur6(u16),
}

impl Bitmap {
    /// Applies a CGACT pixel effect to the source rectangle and returns the new bitmap.
    /// GRADATION keeps the source dimensions, and MOSAIC uses the entire bitmap.
    pub fn apply_pixel_effect(&self, area: Rect, effect: PixelEffect) -> io::Result<Self> {
        let (width, height) = self.size();
        let bounds = Rect::new(0, 0, width, height);
        let area = area.intersect(bounds);
        let output = match effect {
            PixelEffect::Gradation { .. } | PixelEffect::Mosaic { .. } => bounds,
            _ => Rect::new(
                area.left,
                area.top,
                area.right.saturating_sub(area.left).max(0),
                area.bottom.saturating_sub(area.top).max(0),
            ),
        };
        let mut bitmap = self.cropped(output)?;
        let source_has_alpha = self.has_alpha();

        match effect {
            PixelEffect::Saido(level) => {
                let level = checked_level(level, "SAIDO")?;
                adjust_rgb(bitmap.pixels_mut()?, |rgb| saido(rgb, level));
            }
            PixelEffect::Meido(levels) => {
                let tables: [[u8; 256]; 3] = levels.map(|level| {
                    std::array::from_fn(|value| {
                        let value = value as i32;
                        let delta = i32::from(level) - 128;
                        let light = ((255 - value) * delta.max(0)) >> 7;
                        let dark = (value * (-delta).max(0)) >> 7;
                        (value + light - dark) as u8
                    })
                });
                adjust_rgb(bitmap.pixels_mut()?, |rgb| {
                    std::array::from_fn(|i| tables[i][usize::from(rgb[i])])
                });
            }
            PixelEffect::Akarusa(level) => {
                let delta = checked_level(level, "AKARUSA")? - 128;
                adjust_rgb(bitmap.pixels_mut()?, |rgb| {
                    rgb.map(|value| (i32::from(value) + delta).clamp(0, 255) as u8)
                });
            }
            PixelEffect::Gradation { start, end } => {
                gradation(bitmap.pixels_mut()?, area, i64::from(start), i64::from(end));
                bitmap.mark_alpha();
            }
            PixelEffect::Mosaic { size, bottom_up } => {
                let size = checked_level(size, "MOSAIC")? as u32;
                if size > 1 {
                    mosaic(bitmap.pixels_mut()?, size, bottom_up);
                }
            }
            PixelEffect::Blur6(radius) => {
                let radius = checked_level(radius, "BLUR6")?.max(1) as usize;
                blur6(bitmap.pixels_mut()?, radius, source_has_alpha)?;
            }
        }

        if source_has_alpha {
            bitmap.mark_alpha();
        }
        Ok(bitmap)
    }
}

fn checked_level(value: u16, operation: &str) -> io::Result<i32> {
    if value > 256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("CGACT {operation} SET must be in 0..=256"),
        ));
    }
    Ok(i32::from(value))
}

fn adjust_rgb(pixels: &mut Pixels, adjust: impl Fn([u8; 3]) -> [u8; 3]) {
    for pixel in pixels.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        let [r, g, b] = adjust([r, g, b]);
        *pixel = Pixel([r, g, b, a]);
    }
}

fn saido(rgb: [u8; 3], level: i32) -> [u8; 3] {
    let rgb = rgb.map(i32::from);
    let gray = rgb.iter().sum::<i32>() / 3;
    let requested = level - 128;
    let mut gain = requested;
    if requested > 0 {
        // One gain is applied to all channels once any of them would clip.
        for channel in rgb {
            let delta = channel - gray;
            let candidate = channel + ((delta * requested) >> 7);
            if candidate > 255 {
                gain = gain.min(((255 - channel) * 128) / delta);
            } else if candidate < 0 {
                gain = gain.min((-channel * 128) / delta);
            }
        }
    }
    rgb.map(|channel| (channel + (((channel - gray) * gain) >> 7)) as u8)
}

fn gradation(pixels: &mut Pixels, area: Rect, start: i64, end: i64) {
    let weights: Vec<u16> = (0..i64::from(pixels.width()))
        .map(|x| {
            if start <= end {
                if x <= start {
                    255
                } else if x >= end {
                    0
                } else {
                    (255 - (x - start) * 255 / (end - start)) as u16
                }
            } else if x <= end {
                0
            } else if x >= start {
                255
            } else {
                ((x - end) * 255 / (start - end)) as u16
            }
        })
        .collect();
    for y in area.top..area.bottom {
        for (x, weight) in weights.iter().copied().enumerate() {
            let alpha = &mut pixels.get_pixel_mut(x as u32, y as u32)[3];
            *alpha = ((u16::from(*alpha) * weight) / 255) as u8;
        }
    }
}

fn mosaic(pixels: &mut Pixels, size: u32, bottom_up: bool) {
    let (width, height) = pixels.dimensions();
    let first_cell = |center| {
        let leading = center % size;
        if leading == 0 { size } else { leading }
    };
    let vertical_center = if bottom_up {
        height.div_ceil(2)
    } else {
        height / 2
    };
    let first_right = first_cell(width / 2).min(width);
    let mut top = 0;
    let mut bottom = first_cell(vertical_center).min(height);
    while top < height {
        let mut left = 0;
        let mut right = first_right;
        while left < width {
            let mut sum = [0u32; 3];
            for y in top..bottom {
                for x in left..right {
                    let pixel = pixels.get_pixel(x, y);
                    for i in 0..3 {
                        sum[i] += u32::from(pixel[i]);
                    }
                }
            }
            let count = (bottom - top) * (right - left);
            let [r, g, b] = sum.map(|channel| (channel / count) as u8);
            for y in top..bottom {
                for x in left..right {
                    let pixel = pixels.get_pixel_mut(x, y);
                    *pixel = Pixel([r, g, b, pixel[3]]);
                }
            }
            left = right;
            right = (left + size).min(width);
        }
        top = bottom;
        bottom = (top + size).min(height);
    }
}

fn blur6(pixels: &mut Pixels, radius: usize, alpha: bool) -> io::Result<()> {
    let width = pixels.width() as usize;
    let height = pixels.height() as usize;
    let mut horizontal = Vec::new();
    horizontal
        .try_reserve_exact(width * height)
        .map_err(io::Error::other)?;

    for y in 0..height {
        mean_line(
            width,
            radius,
            |x| {
                let [r, g, b, a] = pixels.get_pixel(x as u32, y as u32).0;
                if alpha { [a, 0, 0] } else { [r, g, b] }
            },
            |_, value| horizontal.push(value),
        );
    }
    for x in 0..width {
        mean_line(
            height,
            radius,
            |y| horizontal[y * width + x],
            |y, [r, g, b]| {
                let pixel = pixels.get_pixel_mut(x as u32, y as u32);
                *pixel = Pixel(if alpha {
                    [0, 0, 0, r]
                } else {
                    [r, g, b, pixel[3]]
                });
            },
        );
    }
    Ok(())
}

fn mean_line(
    length: usize,
    radius: usize,
    read: impl Fn(usize) -> [u8; 3],
    mut write: impl FnMut(usize, [u8; 3]),
) {
    let mut sum = [0u32; 3];
    let mut left = 0;
    let mut right = 0;
    for index in 0..length {
        while right < (index + radius + 1).min(length) {
            let pixel = read(right);
            for i in 0..3 {
                sum[i] += u32::from(pixel[i]);
            }
            right += 1;
        }
        if left < index.saturating_sub(radius) {
            let pixel = read(left);
            for i in 0..3 {
                sum[i] -= u32::from(pixel[i]);
            }
            left += 1;
        }
        let count = (right - left) as u32;
        write(index, sum.map(|channel| (channel / count) as u8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Pixel, surface};

    #[test]
    fn meido_uses_per_channel_headroom_and_preserves_alpha() {
        let input = Bitmap::solid(5, 3, [71, 113, 197, 41]).unwrap();
        let output = input
            .apply_pixel_effect(Rect::new(1, 1, 3, 1), PixelEffect::Meido([199, 59, 157]))
            .unwrap();
        assert_eq!(output.size(), (3, 1));
        assert_eq!(output.pixel((2, 0)), Some([173, 53, 210, 41]));
        assert_eq!(input.pixel((3, 1)), Some([71, 113, 197, 41]));
    }

    #[test]
    fn saido_uses_signed_shifts_and_limits_gain_across_all_channels() {
        let input = Bitmap::solid(3, 1, [239, 86, 17, 73]).unwrap();
        let rect = Rect::new(0, 0, 3, 1);
        let output = input
            .apply_pixel_effect(rect, PixelEffect::Saido(39))
            .unwrap();
        assert_eq!(output.pixel((0, 0)), Some([152, 105, 84, 73]));

        let output = input
            .apply_pixel_effect(rect, PixelEffect::Saido(256))
            .unwrap();
        assert_eq!(output.pixel((2, 0)), Some([254, 82, 4, 73]));
    }

    #[test]
    fn akarusa_offsets_every_channel_and_saturates_at_both_ends() {
        let input = Bitmap::solid(3, 1, [7, 121, 211, 53]).unwrap();
        let rect = Rect::new(0, 0, 3, 1);
        let output = input
            .apply_pixel_effect(rect, PixelEffect::Akarusa(61))
            .unwrap();
        assert_eq!(output.pixel((0, 0)), Some([0, 54, 144, 53]));

        let output = input
            .apply_pixel_effect(rect, PixelEffect::Akarusa(193))
            .unwrap();
        assert_eq!(output.pixel((2, 0)), Some([72, 186, 255, 53]));
    }

    #[test]
    fn gradation_ignores_x_bounds_and_uses_unclamped_signed_ramp_endpoints() {
        let input = Bitmap::solid(5, 3, [19, 37, 111, 173]).unwrap();
        let rect = Rect::new(2, 1, 1, 1);
        for (start, end, expected) in [
            (1, 4, [173, 173, 115, 57, 0]),
            (4, 1, [0, 0, 57, 115, 173]),
            (1, -2, [115, 173, 173, 173, 173]),
            (2, 2, [173, 173, 173, 0, 0]),
        ] {
            let output = input
                .apply_pixel_effect(rect, PixelEffect::Gradation { start, end })
                .unwrap();
            assert_eq!(output.size(), (5, 3));
            for (x, alpha) in expected.into_iter().enumerate() {
                let x = x as i64;
                assert_eq!(output.pixel((x, 0)), Some([19, 37, 111, 173]));
                assert_eq!(output.pixel((x, 1)), Some([19, 37, 111, alpha]));
                assert_eq!(output.pixel((x, 2)), Some([19, 37, 111, 173]));
            }
        }
        let opaque = Bitmap::solid(3, 1, [19, 37, 111, 255]).unwrap();
        let output = opaque
            .apply_pixel_effect(
                Rect::new(0, 0, 3, 1),
                PixelEffect::Gradation { start: 4, end: 5 },
            )
            .unwrap();
        assert_eq!(output.pixel((2, 0)), Some([19, 37, 111, 255]));
        assert!(output.has_alpha());
    }

    #[test]
    fn mosaic_averages_centered_cells_and_keeps_each_pixels_alpha() {
        let input = asymmetric([40, 41, 42, 43, 44, 45, 46, 47, 48]);
        let rect = Rect::new(0, 0, 3, 3);
        for (bottom_up, expected) in [
            (false, [8, 19, 19, 44, 43, 43, 44, 43, 43]),
            (true, [9, 48, 48, 9, 48, 48, 77, 10, 10]),
        ] {
            let output = input
                .apply_pixel_effect(rect, PixelEffect::Mosaic { size: 2, bottom_up })
                .unwrap();
            assert_eq!(output.size(), (3, 3));
            for (index, r) in expected.into_iter().enumerate() {
                let xy = ((index % 3) as i64, (index / 3) as i64);
                assert_eq!(output.pixel(xy), Some([r, 7, 97, 40 + index as u8]));
            }
        }

        let unchanged = input
            .apply_pixel_effect(
                rect,
                PixelEffect::Mosaic {
                    size: 0,
                    bottom_up: false,
                },
            )
            .unwrap();
        assert_eq!(unchanged.pixel((1, 0)), Some([33, 7, 97, 41]));
    }

    #[test]
    fn blur6_floors_both_passes_and_blurs_only_alpha_when_marked() {
        let rect = Rect::new(0, 0, 3, 3);
        for alpha in [false, true] {
            let input = if alpha {
                [8, 33, 5, 11, 54, 100, 77, 19, 1]
            } else {
                [255; 9]
            };
            let output = asymmetric(input)
                .apply_pixel_effect(rect, PixelEffect::Blur6(0))
                .unwrap();
            assert_eq!(output.size(), (3, 3));
            assert_eq!(output.has_alpha(), alpha);
            let expected = [26, 35, 48, 33, 34, 35, 40, 43, 43];
            for (index, value) in expected.into_iter().enumerate() {
                let xy = ((index % 3) as i64, (index / 3) as i64);
                let pixel = if alpha {
                    [0, 0, 0, value]
                } else {
                    [value, 7, 97, 255]
                };
                assert_eq!(output.pixel(xy), Some(pixel));
            }
        }

        let mut marked = asymmetric([255; 9]);
        marked.mark_alpha();
        let output = marked
            .apply_pixel_effect(rect, PixelEffect::Blur6(1))
            .unwrap();
        assert_eq!(output.pixel((1, 1)), Some([0, 0, 0, 255]));
        assert!(output.has_alpha());
    }

    fn asymmetric(alpha: [u8; 9]) -> Bitmap {
        let mut pixels = surface(3, 3, [0; 4]).unwrap();
        for ((pixel, value), alpha) in pixels
            .pixels_mut()
            .zip([8, 33, 5, 11, 54, 100, 77, 19, 1])
            .zip(alpha)
        {
            *pixel = Pixel([value, 7, 97, alpha]);
        }
        pixels.into()
    }
}
