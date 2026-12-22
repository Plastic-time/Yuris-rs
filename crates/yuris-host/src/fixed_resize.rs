use std::io;
use std::sync::Arc;

use crate::{Bitmap, Pixel, dimensions, surface};

/// Each axis contains the inclusive source endpoints and the destination
/// length, in signed hundredths of a pixel.
#[derive(Clone, Copy)]
pub struct ResizeAxes {
    pub x: [i32; 3],
    pub y: [i32; 3],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResizePass {
    Scalar,
    Worker,
}

impl ResizePass {
    pub fn for_host() -> Self {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::is_x86_feature_detected!("sse") {
            return Self::Worker;
        }
        Self::Scalar
    }
}

impl Bitmap {
    pub fn resized_fixed(&self, axes: ResizeAxes, pass: ResizePass) -> io::Result<Self> {
        self.resize_linear(axes, pass, false)
    }

    pub fn resized_fixed_500(&self, axes: ResizeAxes, pass: ResizePass) -> io::Result<Self> {
        self.resize_linear(axes, pass, true)
    }

    pub fn resized_nearest(&self, axes: ResizeAxes, version: u32) -> io::Result<Self> {
        let x = axes.x.map(|value| value / 100);
        let y = axes.y.map(|value| value / 100);
        let (w, h) = self.size();
        let width = i64::from(x[2]);
        let height = i64::from(y[2]);
        let alpha = self.has_alpha();
        let opaque_dib = version == 247 && !alpha;
        if !opaque_dib && x == [0, w as i32 - 1, w as i32] && y == [0, h as i32 - 1, h as i32] {
            return Ok(self.clone());
        }
        let blank = if version == 247 {
            [0, 0, 0, 255]
        } else {
            [0; 4]
        };
        let mut output = surface(width, height, blank)?;
        let columns = nearest_samples(x, w);
        let rows = if matches!(version, 247 | 290) {
            let [start, end, length] = y;
            nearest_samples([h as i32 - 1 - end, h as i32 - 1 - start, length], h)
                .into_iter()
                .map(|(dy, sy)| (height as u32 - 1 - dy, h as u32 - 1 - sy))
                .collect()
        } else {
            nearest_samples(y, h)
        };
        let source = match self {
            Self::Image { pixels, .. } => pixels.as_raw().as_chunks::<4>().0,
            Self::Solid { .. } => &[],
        };
        let target = output.as_chunks_mut::<4>().0;
        let mut previous: Option<(u32, usize)> = None;
        for &(dy, sy) in &rows {
            let start = dy as usize * width as usize;
            // Enlarging repeats whole rows.
            if let Some((_, copied)) = previous.filter(|&(row, _)| row == sy) {
                target.copy_within(copied..copied + width as usize, start);
                continue;
            }
            let row = &mut target[start..start + width as usize];
            if let Self::Image { .. } = self {
                let samples = &source[sy as usize * w as usize..][..w as usize];
                for &(dx, sx) in &columns {
                    row[dx as usize] = samples[sx as usize];
                }
            } else {
                for &(dx, sx) in &columns {
                    row[dx as usize] = self.pixel((sx.into(), sy.into())).unwrap_or(blank);
                }
            }
            if opaque_dib {
                for &(dx, _) in &columns {
                    row[dx as usize][3] = 255;
                }
            }
            previous = Some((sy, start));
        }
        Ok(Self::Image {
            pixels: Arc::new(output),
            alpha: Some(alpha),
        })
    }

    /// 247 has no SSE pass for this filter.
    pub fn resized_legacy(
        &self,
        axes: ResizeAxes,
        version: u32,
        pass: ResizePass,
    ) -> io::Result<Self> {
        self.resize_legacy(axes, version, pass, false)
    }

    pub(crate) fn resized_legacy_horizontal(&self, axes: ResizeAxes) -> io::Result<Self> {
        self.resize_legacy(axes, 247, ResizePass::Scalar, true)
    }

    fn resize_legacy(
        &self,
        axes: ResizeAxes,
        version: u32,
        pass: ResizePass,
        horizontal_only: bool,
    ) -> io::Result<Self> {
        let x = axes.x.map(|value| i64::from(value / 100));
        let y = axes.y.map(|value| i64::from(value / 100));
        let (w, h) = self.size();
        let (width, height) = (x[2], y[2]);
        let alpha = self.has_alpha();
        let dib = version == 247;
        let pass = if dib { ResizePass::Scalar } else { pass };
        let mut output = surface(
            width,
            height,
            // A cleared inverse alpha plane is opaque.
            [0, 0, 0, if dib { 255 } else { 0 }],
        )?;
        if w == 0 || h == 0 {
            return Ok(output.into());
        }
        let columns = legacy_samples(x, w, dib);
        let rows = legacy_samples([h - 1 - y[1], h - 1 - y[0], height], h, dib);
        // Early engines keep bottom-up rows. 247 also pads each RGB row to
        // a multiple of four bytes, so a right tap can land in that padding.
        let pitch = if dib { (3 * w + 3) & !3 } else { w };
        let read = |pos: i64, channel: usize| {
            let row = pos / pitch;
            let col = pos % pitch;
            if dib && channel != 3 {
                let byte = col + (2 - channel) as i64;
                let (row, col) = (row + byte / pitch, byte % pitch);
                return self
                    .pixel((col / 3, h - 1 - row))
                    .map_or(0, |pixel| pixel[2 - (col % 3) as usize]);
            }
            self.pixel((if dib { col / 3 } else { col }, h - 1 - row))
                .map_or(0, |pixel| if dib { 255 - pixel[3] } else { pixel[channel] })
        };
        let stride = if dib { 3 } else { 1 };
        for &(dy, sy, fy) in &rows {
            for &(dx, sx, fx) in &columns {
                let p = i64::from(sy) * pitch + i64::from(sx) * stride;
                let color = std::array::from_fn(|channel| {
                    if dib && channel == 3 && !alpha {
                        return 255;
                    }
                    let sample = if horizontal_only {
                        let left = u32::from(read(p, channel));
                        let right = u32::from(read(p + stride, channel));
                        (((256 - fx) * left + fx * right) >> 8) as u8
                    } else {
                        let corners = [p, p + stride, p + pitch, p + pitch + stride]
                            .map(|pos| u32::from(read(pos, channel)));
                        interpolate(corners, fx, fy, pass)
                    };
                    if dib && channel == 3 {
                        255 - sample
                    } else {
                        sample
                    }
                });
                output.put_pixel(dx, height as u32 - 1 - dy, Pixel(color));
            }
        }
        Ok(Self::Image {
            pixels: Arc::new(output),
            alpha: Some(alpha),
        })
    }

    fn resize_linear(&self, axes: ResizeAxes, pass: ResizePass, early: bool) -> io::Result<Self> {
        let width = i64::from(axes.x[2] / 100);
        let height = i64::from(axes.y[2] / 100);
        dimensions(width, height)?;
        let (w, h) = self.size();
        let columns = samples(axes.x, w, true, early);
        // The 500 worker sharpens both weights, the later ones only X.
        let rows = samples(axes.y, h, early && pass == ResizePass::Worker, early);
        let mut output = surface(width, height, [0; 4])?;
        let read = |offset: usize| match self {
            // The native four neighbours are adjacent in linear image memory.
            // Only the extra allocation after the last row is outside the
            // modelled bitmap.
            Bitmap::Image { pixels, .. } => pixels
                .as_raw()
                .as_chunks::<4>()
                .0
                .get(offset)
                .copied()
                .unwrap_or_default(),
            Bitmap::Solid { color, .. } => {
                if offset < (w * h) as usize {
                    *color
                } else {
                    [0; 4]
                }
            }
        };
        let stride = w as usize;
        for &(dy, sy, fy) in &rows {
            let row = sy * stride;
            for &(dx, sx, fx) in &columns {
                let p = row + sx;
                let neighbors = [read(p), read(p + 1), read(p + stride), read(p + stride + 1)];
                let color = std::array::from_fn(|channel| {
                    let [tl, tr, bl, br] = neighbors.map(|pixel| u32::from(pixel[channel]));
                    interpolate([tl, tr, bl, br], fx, fy, pass)
                });
                output.put_pixel(dx, dy, Pixel(color));
            }
        }
        Ok(Self::Image {
            pixels: Arc::new(output),
            alpha: Some(self.has_alpha()),
        })
    }
}

fn nearest_samples(axis: [i32; 3], source: i64) -> Vec<(u32, u32)> {
    let [start, end, length] = axis;
    let mut samples = Vec::new();
    if length <= 0 {
        return samples;
    }
    let step = end.wrapping_sub(start).wrapping_add(1).wrapping_shl(16) / length;
    let mut position = 0_u32;
    for dest in 0..length as u32 {
        let index = i64::from(start) + i64::from(position >> 16);
        if index >= source {
            break;
        }
        if index < 0 {
            samples.clear();
        } else {
            samples.push((dest, index as u32));
        }
        position = position.wrapping_add(step as u32);
    }
    samples
}

fn legacy_samples(axis: [i64; 3], source: i64, dib: bool) -> Vec<(u32, u32, u32)> {
    let [start, end, length] = axis;
    let span = end - start + i64::from(!dib);
    let mut samples = Vec::new();
    for dest in 0..length {
        let q = (((dest << 16) / length) * span) >> 8;
        let index = start + (q >> 8);
        if index >= source {
            break;
        }
        if index < 0 {
            samples.clear();
        } else {
            samples.push((dest as u32, index as u32, (q & 255) as u32));
        }
    }
    samples
}

fn samples(axis: [i32; 3], source: i64, sharpen: bool, early: bool) -> Vec<(u32, usize, u32)> {
    let [start, end, length] = axis.map(i64::from);
    let extent = end - start;
    let base = start / 100;
    let fraction = (start % 100) * 256 / 100;
    let divisor = if length == 100 { 100 } else { length - 100 };
    let (before, after) = if early || length < extent {
        (fraction, 0)
    } else {
        (0, fraction)
    };
    let mut samples = Vec::with_capacity((length / 100) as usize);
    for dest in 0..length / 100 {
        let q = extent * (256 * dest + before) / divisor + after;
        let index = base + (q >> 8);
        if index < 0 {
            samples.clear();
            continue;
        }
        if index >= source {
            break;
        }
        let t = q & 255;
        let weight = if sharpen {
            ((5 * t - 128) / 4).clamp(0, 255)
        } else {
            t
        };
        samples.push((dest as u32, index as usize, weight as u32));
    }
    samples
}

fn interpolate(corners: [u32; 4], fx: u32, fy: u32, pass: ResizePass) -> u8 {
    let [tl, tr, bl, br] = corners;
    let h0 = (256 - fx) * tl + fx * tr;
    let h1 = (256 - fx) * bl + fx * br;
    let top = 256 - fy;
    match pass {
        ResizePass::Scalar => (((h0 >> 8) * top + (h1 >> 8) * fy) >> 8) as u8,
        ResizePass::Worker => (((h0 * top) >> 16) + ((h1 * fy) >> 16)) as u8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_resize_keeps_the_native_alpha_flag_separate_from_the_pixel() {
        let bitmap = Bitmap::with_native_alpha(surface(5, 3, [19, 63, 211, 0]).unwrap(), false);
        let scaled = bitmap
            .resized_nearest(
                ResizeAxes {
                    x: [0, 400, 300],
                    y: [0, 200, 200],
                },
                481,
            )
            .unwrap();
        assert!(!scaled.has_alpha());
        assert_eq!(scaled.pixel((1, 1)).unwrap(), [19, 63, 211, 0]);
        let mut target = surface(3, 2, [0, 0, 0, 255]).unwrap();
        let clip = crate::Rect::image(&target);
        scaled.draw(&mut target, (0, 0), clip, 256, crate::Blend::Normal);
        assert_eq!(target.get_pixel(1, 1).0, [19, 63, 211, 255]);
    }

    #[test]
    fn nearest_resize_reads_each_pixel_it_names() {
        let image = Bitmap::with_native_alpha(
            crate::Pixels::from_fn(7, 5, |x, y| {
                Pixel([x as u8, y as u8, (x * y) as u8, (40 * x + y) as u8])
            }),
            true,
        );
        let solid = Bitmap::solid(7, 5, [9, 8, 7, 6]).unwrap();
        for source in [image, solid] {
            for version in [247, 290, 481, 500, 555] {
                for (x, y) in [
                    ([0, 6, 21], [0, 4, 15]),
                    ([0, 6, 3], [0, 4, 2]),
                    ([2, 5, 9], [1, 3, 8]),
                    ([-2, 9, 13], [-3, 8, 11]),
                    ([5, 1, 6], [4, 0, 7]),
                ] {
                    let axes = ResizeAxes {
                        x: x.map(|value| 100 * value),
                        y: y.map(|value| 100 * value),
                    };
                    let output = source.resized_nearest(axes, version).unwrap();
                    let flipped = matches!(version, 247 | 290);
                    let rows = if flipped {
                        [4 - y[1], 4 - y[0], y[2]]
                    } else {
                        y
                    };
                    let (columns, rows) = (nearest_samples(x, 7), nearest_samples(rows, 5));
                    let blank = [0, 0, 0, if version == 247 { 255 } else { 0 }];
                    for dy in 0..y[2] as u32 {
                        for dx in 0..x[2] as u32 {
                            let row = if flipped { y[2] as u32 - 1 - dy } else { dy };
                            let sx = columns.iter().find(|sample| sample.0 == dx);
                            let sy = rows.iter().find(|sample| sample.0 == row);
                            let expected = sx.zip(sy).map_or(blank, |(sx, sy)| {
                                let sy = if flipped { 4 - sy.1 } else { sy.1 };
                                let mut color = source.pixel((sx.1.into(), sy.into())).unwrap();
                                if version == 247 && !source.has_alpha() {
                                    color[3] = 255;
                                }
                                color
                            });
                            let point = (dx.into(), dy.into());
                            assert_eq!(output.pixel(point), Some(expected), "{version} {point:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn reversed_nearest_rows_clear_only_the_invalid_part() {
        let source = Bitmap::from(crate::Pixels::from_fn(3, 1, |x, _| {
            Pixel([(x + 1) as u8, 7, 19, 255])
        }));
        let axes = ResizeAxes {
            x: [200, 0, 300],
            y: [0, 0, 100],
        };
        for (version, blank) in [(247, [0, 0, 0, 255]), (290, [0; 4])] {
            let output = source.resized_nearest(axes, version).unwrap();
            // The second 16.16 coordinate is a wrapped unsigned value.
            assert_eq!(output.pixel((0, 0)), Some([3, 7, 19, 255]));
            assert_eq!(output.pixel((1, 0)), Some(blank));
            assert_eq!(output.pixel((2, 0)), Some(blank));
        }
        // The raw coordinates are -65535, 0 and -1. The last negative
        // sample advances the clipping start beyond the pixel at index 0.
        assert!(nearest_samples([-65_535, -65_539, 3], 3).is_empty());
    }

    #[test]
    fn four_leaf_size_produces_opaque_pixels_without_an_alpha_plane() {
        let source = Bitmap::with_native_alpha(surface(1, 1, [182, 217, 49, 1]).unwrap(), false);
        for width in [100, 200] {
            let result = source
                .resized_nearest(
                    ResizeAxes {
                        x: [0, 0, width],
                        y: [0, 0, 100],
                    },
                    247,
                )
                .unwrap();
            assert_eq!(result.pixel((0, 0)), Some([182, 217, 49, 255]));
            assert!(!result.has_alpha());
        }
    }

    #[test]
    fn four_leaf_size2_keeps_dib_padding_and_the_absent_alpha_plane() {
        let source = Bitmap::with_native_alpha(
            crate::Pixels::from_fn(2, 2, |x, y| {
                Pixel(if (x, y) == (1, 1) {
                    [90, 130, 170, 18]
                } else {
                    [29, 37, 11, 27]
                })
            }),
            false,
        );
        let output = source
            .resized_legacy(
                ResizeAxes {
                    x: [100, 300, 300],
                    y: [100, 100, 100],
                },
                247,
                ResizePass::Scalar,
            )
            .unwrap();
        // Native RGB is BGR with pitch 8. The weight 170 combines the
        // bottom row's second pixel with two pad bytes and the next row's B.
        assert_eq!(output.pixel((1, 0)), Some([37, 43, 57, 255]));
        assert_eq!(output.pixel((2, 0)), Some([0, 0, 0, 255]));
        assert!(!output.has_alpha());
    }

    #[test]
    fn four_leaf_smoothing_filters_the_stored_inverse_alpha_bytes() {
        use crate::{Pixels, ResizeFilter};

        let source = Bitmap::from(Pixels::from_fn(2, 2, |x, y| {
            Pixel([23, 51, 115, 120 + (2 * y + x) as u8])
        }));
        let linear = ResizeAxes {
            x: [0, 100, 300],
            y: [0, 100, 200],
        };
        let reduce = ResizeAxes {
            x: [0, 100, 100],
            y: [0, 100, 100],
        };
        let size2 = source
            .resized_legacy(linear, 247, ResizePass::Scalar)
            .unwrap();
        let horizontal = source
            .resampled(linear, ResizeFilter::Size2Alt, 247)
            .unwrap();
        let size3 = source.resampled(reduce, ResizeFilter::Size3, 247).unwrap();
        let corners = source
            .resampled(reduce, ResizeFilter::Size3Alt, 247)
            .unwrap();
        for (mut result, expected) in [
            (size2, &[121, 122, 122, 122, 123, 123][..]),
            (horizontal, &[122, 123, 123, 122, 123, 123]),
            (size3, &[122]),
            (corners, &[122]),
        ] {
            let alpha: Vec<_> = result
                .pixels_mut()
                .unwrap()
                .pixels()
                .map(|p| p[3])
                .collect();
            assert_eq!(alpha, expected);
        }
    }

    #[test]
    fn linear_filters_preserve_a_disabled_alpha_flag_with_raw_alpha_bytes() {
        let source = Bitmap::with_native_alpha(
            crate::Pixels::from_pixel(2, 2, Pixel([19, 63, 211, 40])),
            false,
        );
        let axes = ResizeAxes {
            x: [0, 0, 100],
            y: [0, 0, 100],
        };
        let legacy = source
            .resized_legacy(axes, 290, ResizePass::Scalar)
            .unwrap();
        let modern = source.resized_fixed(axes, ResizePass::Scalar).unwrap();
        for output in [legacy, modern] {
            assert_eq!(output.pixel((0, 0)), Some([19, 63, 211, 40]));
            assert!(!output.has_alpha());
        }
    }

    fn samples(axis: [i32; 3], source: i64, sharpen: bool) -> Vec<(u32, usize, u32)> {
        super::samples(axis, source, sharpen, false)
    }

    #[test]
    fn fixed_resize_axes_keep_fractional_scale_and_clip_signed_edges() {
        assert_eq!(
            samples([25, 225, 500], 7, true),
            [(0, 0, 48), (1, 0, 208), (2, 1, 48), (3, 1, 208), (4, 2, 48)]
        );
        assert_eq!(
            samples([125, 535, 351], 7, true),
            [(0, 1, 98), (1, 3, 0), (2, 4, 183)]
        );
        assert_eq!(
            samples([-33, 357, 559], 9, false),
            [(1, 0, 133), (2, 1, 95), (3, 2, 56), (4, 3, 18)]
        );
        assert_eq!(samples([25, 325, 100], 7, false), [(0, 0, 192)]);
        assert_eq!(samples([225, 725, 550], 4, false), [(0, 2, 64), (1, 3, 92)]);
        // Only the horizontal weight is sharpened, up to 255.
        assert_eq!(samples([99, 499, 100], 7, true), [(0, 3, 255)]);
        assert_eq!(samples([99, 499, 100], 7, false), [(0, 3, 244)]);
        // The first drawn sample follows the last negative one, so a run that
        // ends below zero draws nothing.
        assert_eq!(samples([600, -200, 800], 7, true), []);
        // A run stops at the first sample past the source.
        assert_eq!(samples([900, 100, 800], 7, true), []);
        assert_eq!(
            samples([300, 100, 300], 7, false),
            [(0, 3, 0), (1, 2, 0), (2, 1, 0)]
        );
        // An equal length keeps the fraction out of the scaled position.
        assert_eq!(samples([25, 525, 500], 7, false)[4], (4, 5, 64));
    }

    #[test]
    fn the_500_worker_sharpens_both_axes() {
        let source = crate::Pixels::from_fn(4, 4, |_, y| Pixel([40 * y as u8, 0, 0, 255]));
        let rows = |pass, early: bool| {
            let bitmap = Bitmap::from(source.clone());
            let axes = ResizeAxes {
                x: [0, 300, 400],
                y: [0, 300, 800],
            };
            let mut resized = if early {
                bitmap.resized_fixed_500(axes, pass).unwrap()
            } else {
                bitmap.resized_fixed(axes, pass).unwrap()
            };
            let pixels = resized.pixels_mut().unwrap();
            [0, 1, 2, 3, 4, 5, 6, 7].map(|y| pixels.get_pixel(1, y)[0])
        };
        // q is 0, 109, 219, 1:73, 1:182, 2:36, 2:146 and 3:0. The worker
        // turns the fractions into 104, 241, 59, 195, 13 and 150.
        assert_eq!(
            rows(ResizePass::Worker, true),
            [0, 16, 37, 48, 69, 81, 103, 120]
        );
        // Row 2 is 40*219/256, and row 4 is 40 + 40*182/256.
        assert_eq!(rows(ResizePass::Scalar, true)[2..5], [34, 51, 68]);
        assert_eq!(rows(ResizePass::Worker, false)[2], 34);
    }

    #[test]
    fn the_290_worker_rounds_each_row_product() {
        let source =
            crate::Pixels::from_fn(4, 4, |x, y| Pixel([(60 * x + 20 * y) as u8, 0, 0, 255]));
        let resized = |version, pass| {
            let axes = ResizeAxes {
                x: [0, 300, 300],
                y: [0, 300, 300],
            };
            let mut resized = Bitmap::from(source.clone())
                .resized_legacy(axes, version, pass)
                .unwrap();
            let pixels = resized.pixels_mut().unwrap();
            [0, 1, 2].map(|y| [0, 1, 2].map(|x| pixels.get_pixel(x, y)[0]))
        };
        // Positions are 0, 1:85 and 2:170, with rows counted from the bottom.
        assert_eq!(
            resized(290, ResizePass::Worker),
            [[6, 86, 166], [32, 113, 192], [60, 139, 219]]
        );
        assert_eq!(resized(290, ResizePass::Scalar)[1], [33, 112, 192]);
        let dib = resized(247, ResizePass::Scalar);
        assert_eq!(resized(247, ResizePass::Worker), dib);
    }

    #[test]
    fn fixed_resize_passes_round_at_different_steps_and_keep_linear_neighbours() {
        assert_eq!(
            interpolate([183, 166, 172, 155], 98, 234, ResizePass::Scalar),
            165
        );
        assert_eq!(
            interpolate([183, 166, 172, 155], 98, 234, ResizePass::Worker),
            166
        );
        assert_eq!(interpolate([255; 4], 98, 234, ResizePass::Scalar), 255);
        assert_eq!(interpolate([255; 4], 98, 234, ResizePass::Worker), 254);
        let image = crate::Pixels::from_fn(2, 3, |x, y| {
            Pixel([(13 + 17 * x + 13 * y) as u8, 0, 0, 255])
        });
        let mut result = Bitmap::from(image)
            .resized_fixed(
                ResizeAxes {
                    x: [153, 153, 100],
                    y: [0, 0, 100],
                },
                ResizePass::Worker,
            )
            .unwrap();
        assert_eq!(
            result.pixels_mut().unwrap().get_pixel(0, 0).0,
            [27, 0, 0, 255]
        );
    }
}
