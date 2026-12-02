use std::io;

use crate::{Bitmap, Pixel, Pixels, Rect, surface};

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
        self.apply_native_pixel_effect(area, effect, 0, false)
    }

    pub fn apply_native_pixel_effect(
        &self,
        area: Rect,
        effect: PixelEffect,
        version: u32,
        named_destination: bool,
    ) -> io::Result<Self> {
        let (width, height) = self.size();
        let bounds = Rect::new(0, 0, width, height);
        let area = area.intersect(bounds);
        match effect {
            PixelEffect::Saido(level) => {
                let level = checked_level(level, "SAIDO")?;
                adjust_rgb(
                    self,
                    area,
                    matches!(version, 290 | 481 | 500 | 555),
                    |rgb| saido(rgb, level),
                )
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
                adjust_rgb(self, area, false, |rgb| {
                    std::array::from_fn(|i| tables[i][usize::from(rgb[i])])
                })
            }
            PixelEffect::Akarusa(level) => {
                let delta = checked_level(level, "AKARUSA")? - 128;
                adjust_rgb(
                    self,
                    area,
                    matches!(version, 290 | 481 | 500 | 555),
                    |rgb| rgb.map(|value| (i32::from(value) + delta).clamp(0, 255) as u8),
                )
            }
            PixelEffect::Gradation { start, end } => {
                let (start, end) = (i64::from(start), i64::from(end));
                if version >= 555 && named_destination {
                    return named_gradation(self, area, start, end);
                }
                let mut bitmap = self.clone();
                gradation(bitmap.pixels_mut()?, area, start, end);
                bitmap.mark_alpha();
                Ok(bitmap)
            }
            PixelEffect::Mosaic { size, bottom_up } => {
                let size = checked_level(size, "MOSAIC")? as u32;
                let mut bitmap = self.clone();
                if size > 1 {
                    mosaic(bitmap.pixels_mut()?, size, bottom_up);
                }
                Ok(bitmap)
            }
            PixelEffect::Blur6(radius) => {
                let radius = i64::from(checked_level(radius, "BLUR6")?.max(1));
                native_blur6(self, area, radius, self.has_alpha())
            }
        }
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

fn adjust_rgb(
    source: &Bitmap,
    area: Rect,
    alpha_from_row_origin: bool,
    adjust: impl Fn([u8; 3]) -> [u8; 3],
) -> io::Result<Bitmap> {
    let area = Rect::new(
        area.left,
        area.top,
        area.right.saturating_sub(area.left).max(0),
        area.bottom.saturating_sub(area.top).max(0),
    );
    let mut bitmap = source.cropped(area)?;
    for (x, y, pixel) in bitmap.pixels_mut()?.enumerate_pixels_mut() {
        let [r, g, b, mut a] = pixel.0;
        // Some workers offset only the RGB load by the source X.
        if alpha_from_row_origin && area.left > 0 {
            a = source
                .pixel((i64::from(x), area.top + i64::from(y)))
                .map_or(0, |rgba| rgba[3]);
        }
        let [r, g, b] = adjust([r, g, b]);
        *pixel = Pixel([r, g, b, a]);
    }
    bitmap.set_alpha(source.has_alpha());
    Ok(bitmap)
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
        .map(|x| gradation_weight(x, start, end))
        .collect();
    for y in area.top..area.bottom {
        for (x, weight) in weights.iter().copied().enumerate() {
            let alpha = &mut pixels.get_pixel_mut(x as u32, y as u32)[3];
            *alpha = ((u16::from(*alpha) * weight) / 255) as u8;
        }
    }
}

fn gradation_weight(x: i64, start: i64, end: i64) -> u16 {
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
}

fn named_gradation(source: &Bitmap, area: Rect, start: i64, end: i64) -> io::Result<Bitmap> {
    let width = area.right.saturating_sub(area.left).max(0);
    let height = area.bottom.saturating_sub(area.top).max(0);
    let mut output = surface(width, height, [0; 4])?;
    let (source_width, _) = source.size();
    // The worker copies and edits rows in source order. The caller attaches
    // the visible prefix with the crop's dimensions.
    for (i, pixel) in output.pixels_mut().enumerate() {
        let (x, y) = (i as i64 % source_width, i as i64 / source_width);
        if let Some(mut rgba) = source.pixel((x, y)) {
            if (area.top..area.bottom).contains(&y) {
                let weight = gradation_weight(x, start, end);
                rgba[3] = ((u16::from(rgba[3]) * weight) / 255) as u8;
            }
            *pixel = Pixel(rgba);
        }
    }
    Ok(Bitmap::with_native_alpha(output, true))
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

fn native_blur6(source: &Bitmap, area: Rect, radius: i64, alpha: bool) -> io::Result<Bitmap> {
    let (width, height) = source.size();
    let crop_width = area.right.saturating_sub(area.left).max(0);
    let crop_height = area.bottom.saturating_sub(area.top).max(0);
    let mut output = surface(crop_width, crop_height, [0; 4])?;
    if crop_width == 0 || crop_height == 0 {
        return Ok(Bitmap::with_native_alpha(output, alpha));
    }

    let source_pixel = |index: i64| {
        source
            .pixel((index % width, index / width))
            .unwrap_or_default()
    };
    let mut horizontal = Vec::new();
    horizontal
        .try_reserve_exact((width * height) as usize)
        .map_err(io::Error::other)?;
    horizontal.resize((width * height) as usize, [0; 3]);
    for y in area.top..area.bottom {
        let row = y * width;
        native_mean_line(
            area.left..area.right,
            radius,
            |x| {
                let [r, g, b, a] = source_pixel(row + x);
                if alpha { [a, 0, 0] } else { [r, g, b] }
            },
            |x, value| {
                if let Some(slot) = horizontal.get_mut((row + x) as usize) {
                    *slot = value;
                }
            },
        );
    }
    for x in area.left..area.right {
        native_mean_line(
            area.top..area.bottom,
            radius,
            |y| {
                horizontal
                    .get((y * width + x) as usize)
                    .copied()
                    .unwrap_or_default()
            },
            |y, [r, g, b]| {
                // The second pass keeps absolute X/Y while stepping by the
                // destination stride. Bytes past the visible area are discarded.
                let offset = y * crop_width + x;
                if (0..crop_width * crop_height).contains(&offset) {
                    let pixel = if alpha {
                        [0, 0, 0, r]
                    } else {
                        [r, g, b, source_pixel(offset)[3]]
                    };
                    output.put_pixel(
                        (offset % crop_width) as u32,
                        (offset / crop_width) as u32,
                        Pixel(pixel),
                    );
                }
            },
        );
    }
    Ok(Bitmap::with_native_alpha(output, alpha))
}

fn native_mean_line(
    range: std::ops::Range<i64>,
    radius: i64,
    read: impl Fn(i64) -> [u8; 3],
    mut write: impl FnMut(i64, [u8; 3]),
) {
    let mut sum = [0u32; 3];
    let add = |sum: &mut [u32; 3], index| {
        for (sum, sample) in sum.iter_mut().zip(read(index)) {
            *sum = sum.wrapping_add(u32::from(sample));
        }
    };
    let subtract = |sum: &mut [u32; 3], index| {
        for (sum, sample) in sum.iter_mut().zip(read(index)) {
            *sum = sum.wrapping_sub(u32::from(sample));
        }
    };
    let average = |sum: [u32; 3], count| sum.map(|channel| (channel / count) as u8);
    for i in range.start..=range.start + radius {
        add(&mut sum, i);
    }
    let mut count = (radius + 1) as u32;
    write(range.start, average(sum, count));
    for i in range.start + 1..=range.start + radius {
        add(&mut sum, i + radius);
        count += 1;
        write(i, average(sum, count));
    }
    // A short run still executes both ends. The tail may overwrite values
    // written by the ramp and read samples before the crop.
    for i in range.start + radius + 1..range.end - radius {
        subtract(&mut sum, i - radius - 1);
        add(&mut sum, i + radius);
        write(i, average(sum, count));
    }
    for i in range.end - radius..range.end {
        subtract(&mut sum, i - radius - 1);
        count -= 1;
        write(i, average(sum, count));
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

        let input = Bitmap::solid(1, 1, [200, 5, 87, 71]).unwrap();
        let output = input
            .apply_pixel_effect(Rect::new(0, 0, 1, 1), PixelEffect::Saido(256))
            .unwrap();
        // Gray 97 gives a green delta of -92. Green limits the gain to 6.
        assert_eq!(output.pixel((0, 0)), Some([204, 0, 86, 71]));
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

    #[test]
    fn saturation_and_brightness_take_cropped_alpha_from_row_origin() {
        let input = Bitmap::from(Pixels::from_fn(3, 3, |x, y| {
            Pixel([
                (16 * x + 13 * y) as u8,
                91,
                111,
                (30 + y * 20 + x * 3) as u8,
            ])
        }));
        let area = Rect::new(1, 1, 2, 1);
        for version in [290, 481, 500, 555] {
            for effect in [PixelEffect::Saido(128), PixelEffect::Akarusa(128)] {
                let output = input
                    .apply_native_pixel_effect(area, effect, version, true)
                    .unwrap();
                // R follows crop X=1, while A begins at source X=0 on row 1.
                assert_eq!(output.pixel((0, 0)), Some([29, 91, 111, 50]));
                assert_eq!(output.pixel((1, 0)), Some([45, 91, 111, 53]));
            }
            let output = input
                .apply_native_pixel_effect(area, PixelEffect::Meido([128; 3]), version, true)
                .unwrap();
            assert_eq!(output.pixel((0, 0)), Some([29, 91, 111, 53]));
        }
    }

    #[test]
    fn color_effect_keeps_the_source_alpha_flag_after_an_opaque_crop() {
        let source = Bitmap::from(Pixels::from_fn(2, 1, |x, _| {
            Pixel([117, 23, 73, if x == 0 { 55 } else { 255 }])
        }));
        let clip = Rect::new(1, 0, 1, 1);
        let output = source
            .apply_native_pixel_effect(clip, PixelEffect::Meido([128; 3]), 481, true)
            .unwrap();
        assert_eq!(output.pixel((0, 0)), Some([117, 23, 73, 255]));
        assert!(output.has_alpha());
        assert_eq!(
            source
                .apply_pixel_effect(clip, PixelEffect::Akarusa(257))
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn drapri_named_gradation_keeps_the_linear_prefix_at_crop_dimensions() {
        let input = Bitmap::from(Pixels::from_fn(5, 2, |x, y| {
            Pixel([(19 + 5 * y + x) as u8, 37, 111, 200])
        }));
        let output = input
            .apply_native_pixel_effect(
                Rect::new(1, 0, 3, 2),
                PixelEffect::Gradation { start: 0, end: 4 },
                555,
                true,
            )
            .unwrap();
        assert!(output.has_alpha());
        assert_eq!(output.size(), (3, 2));
        assert_eq!(output.pixel((0, 0)), Some([19, 37, 111, 200]));
        // The source's ten pixels fit in the crop allocation's extra row
        // and extra pixel. Visible indices 1–3 keep source row 0.
        assert_eq!(output.pixel((1, 0)), Some([20, 37, 111, 150]));
        assert_eq!(output.pixel((2, 0)), Some([21, 37, 111, 100]));
        assert_eq!(output.pixel((0, 1)), Some([22, 37, 111, 50]));
        assert_eq!(output.pixel((1, 1)), Some([23, 37, 111, 0]));
        assert_eq!(output.pixel((2, 1)), Some([24, 37, 111, 200]));
    }

    #[test]
    fn erewhon_blur6_short_horizontal_crop_runs_native_ramp_and_tail() {
        let input = Bitmap::from(Pixels::from_fn(9, 6, |x, _| {
            Pixel([
                [4, 8, 11, 20, 40, 60, 80, 100, 227][x as usize],
                17,
                71,
                255,
            ])
        }));
        let output = input
            .apply_native_pixel_effect(Rect::new(3, 0, 2, 6), PixelEffect::Blur6(2), 481, false)
            .unwrap();
        assert_eq!(output.size(), (2, 6));
        // The leading ramp adds source X=3…7, sum 300. The tail at X=3
        // subtracts X=0, giving 296/4=74. At X=4 it removes X=1, giving 288/3=96.
        // The output has stride 2. Native indices 3 and 4 remain visible.
        assert_eq!(output.pixel((1, 1)), Some([74, 17, 71, 255]));
        assert_eq!(output.pixel((0, 2)), Some([96, 17, 71, 255]));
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
