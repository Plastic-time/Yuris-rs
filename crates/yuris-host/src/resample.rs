use std::io;
use std::sync::Arc;

use crate::{Bitmap, Pixel, Pixels, ResizeAxes, ResizePass, dimensions, surface};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResizeFilter {
    Size3,
    Size4(i64),
    Size5,
}

impl Bitmap {
    pub fn resampled(
        &self,
        axes: ResizeAxes,
        filter: ResizeFilter,
        version: u32,
    ) -> io::Result<Self> {
        let width = i64::from(axes.x[2] / 100);
        let height = i64::from(axes.y[2] / 100);
        dimensions(width, height)?;
        let bitmap = NativeRows {
            bitmap: self,
            bottom_up: version < 300,
        };
        let mut pixels = surface(width, height, [0; 4])?;
        match filter {
            ResizeFilter::Size3 if version == 247 => box_reduce(&bitmap, &mut pixels, axes, false)?,
            ResizeFilter::Size3 => reconstruct(&bitmap, &mut pixels, axes, 1, 256, cubic_weights),
            ResizeFilter::Size4(mode) => size4(&bitmap, &mut pixels, axes, mode, version)?,
            // The 290 routine prepares interpolation tables and clears its clipped area.
            ResizeFilter::Size5 if version < 300 => {}
            ResizeFilter::Size5 if version == 500 => {
                reconstruct(&bitmap, &mut pixels, axes, 2, 1, sinc_weights);
            }
            ResizeFilter::Size5 => lanczos(&bitmap, &mut pixels, version >= 555),
        }
        Ok(Self::Image {
            pixels: Arc::new(pixels),
            alpha: Some(self.has_alpha()),
        })
    }

    pub fn rotated(&self, mode: i64, set: i64, version: u32) -> io::Result<Self> {
        if !matches!(mode, 1 | 2) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("CGACT ROTATION={mode}"),
            ));
        }
        let angle = i64::from(set as i32 % 360);
        if angle == 0 {
            return Ok(self.clone());
        }
        let (width, height) = self.size();
        if width == 0 || height == 0 {
            return Ok(self.clone());
        }
        let alpha = self.has_alpha() || version != 247 && angle % 180 != 0;
        let blank = [0, 0, 0, if alpha { 0 } else { 255 }];
        let mut pixels = surface(width, height, blank)?;
        let bitmap = NativeRows {
            bitmap: self,
            bottom_up: version < 300,
        };
        if angle == 180 {
            for x in 0..width {
                for y in 0..height {
                    let color = self.pixel((width - 1 - x, height - 1 - y)).unwrap_or(blank);
                    pixels.put_pixel(x as u32, y as u32, Pixel(color));
                }
            }
        } else if angle > 0 {
            rotate_rows(&bitmap, &mut pixels, angle, mode == 2);
        }
        Ok(Self::Image {
            pixels: Arc::new(pixels),
            alpha: Some(alpha),
        })
    }
}

struct NativeRows<'a> {
    bitmap: &'a Bitmap,
    bottom_up: bool,
}

impl NativeRows<'_> {
    fn source_y(&self, y: i64) -> i64 {
        if self.bottom_up {
            self.bitmap.size().1 - 1 - y
        } else {
            y
        }
    }

    fn destination_y(&self, output: &Pixels, y: u32) -> u32 {
        if self.bottom_up {
            output.height() - 1 - y
        } else {
            y
        }
    }

    fn linear_pixel(&self, index: i64) -> Option<[u8; 4]> {
        let (width, height) = self.bitmap.size();
        if !(0..width * height).contains(&index) {
            return None;
        }
        self.bitmap
            .pixel((index % width, self.source_y(index / width)))
    }

    fn unaligned_pixel(&self, offset: i64) -> [u8; 4] {
        [2, 1, 0, 3].map(|channel| {
            let byte = offset + channel;
            let pixel = self.linear_pixel(byte.div_euclid(4)).unwrap_or_default();
            pixel[[2, 1, 0, 3][byte.rem_euclid(4) as usize]]
        })
    }

    fn integer_axes(&self, axes: ResizeAxes) -> ([i64; 3], [i64; 3]) {
        let x = axes.x.map(|v| i64::from(v / 100));
        let mut y = axes.y.map(|v| i64::from(v / 100));
        [y[0], y[1]] = if self.bottom_up {
            [self.source_y(y[1]), self.source_y(y[0])]
        } else {
            [y[0], y[1]]
        };
        (x, y)
    }
}

fn reconstruct<const TAPS: usize>(
    bitmap: &NativeRows<'_>,
    output: &mut Pixels,
    axes: ResizeAxes,
    leading_taps: i64,
    scale: i32,
    weights: impl Fn(i64) -> [i32; TAPS],
) {
    let (width, height) = bitmap.bitmap.size();
    let (x, y) = bitmap.integer_axes(axes);
    let columns = integer_samples(x, width);
    let rows = integer_samples(y, height);
    for (dy, sy, fy) in rows {
        let dy = bitmap.destination_y(output, dy);
        let wy = weights(fy);
        for &(dx, sx, fx) in &columns {
            let wx = weights(fx);
            let mut value = [0; 4];
            let mut total = 0;
            for (row, wy) in wy.into_iter().enumerate() {
                let start = (sy + row as i64 - leading_taps) * width + sx - leading_taps;
                for (column, wx) in wx.into_iter().enumerate() {
                    if let Some(pixel) = bitmap.linear_pixel(start + column as i64) {
                        let weight = wx * wy / scale;
                        total += weight;
                        for (sum, c) in value.iter_mut().zip(pixel) {
                            *sum += i32::from(c) * weight;
                        }
                    }
                }
            }
            let divisor = if total == 0 { 1 } else { total };
            output.put_pixel(
                dx,
                dy,
                Pixel(value.map(|c| (c / divisor).clamp(0, 255) as u8)),
            );
        }
    }
}

fn integer_samples([start, end, length]: [i64; 3], source: i64) -> Vec<(u32, i64, i64)> {
    let extent = end - start + 1;
    let q = |i: i64| -> i64 { ((i * 65536 / length) * extent) >> 8 };
    visible_span(length, source, |i| start + (q(i) >> 8))
        .map(|i| (i as u32, start + (q(i) >> 8), q(i) & 255))
        .collect()
}

fn visible_span(length: i64, source: i64, sample: impl Fn(i64) -> i64) -> std::ops::Range<i64> {
    let mut start = 0;
    for i in 0..length {
        let index = sample(i);
        if index < 0 {
            start = i + 1;
        } else if index >= source {
            return start..i;
        }
    }
    start..length
}

fn cubic_weights(fraction: i64) -> [i32; 4] {
    [256 + fraction, fraction, 256 - fraction, 512 - fraction].map(|d| {
        // The native table truncates the signed result after multiplying K by 256.
        let numerator = if d <= 256 {
            256 * 65536 - 512 * d * d + d * d * d
        } else {
            (256 - d) * (512 - d) * (512 - d)
        };
        (numerator / 65536) as i32
    })
}

fn sinc_weights(fraction: i64) -> [i32; 5] {
    std::array::from_fn(|i| {
        let distance = fraction as f64 / 256.0 + 2.0 - i as f64;
        (256.0 * sinc(distance, ENGINE_PI) * sinc(distance * 0.5, ENGINE_PI)) as i32
    })
}

fn box_reduce(
    bitmap: &NativeRows<'_>,
    output: &mut Pixels,
    axes: ResizeAxes,
    sse_half: bool,
) -> io::Result<()> {
    let width = bitmap.bitmap.size().0;
    let (x, y) = bitmap.integer_axes(axes);
    let step = width / i64::from(output.width());
    if step == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "CGACT box filter requires an integer reduction of at least one",
        ));
    }
    for dy in 0..output.height() {
        let row = y[0] + i64::from(dy) * step;
        let dy = bitmap.destination_y(output, dy);
        for dx in 0..output.width() {
            let column = x[0] + i64::from(dx) * step;
            let offset = row * width + column;
            if step == 2 && sse_half {
                let [tl, tr, bl, br] = [offset, offset + 1, offset + width, offset + width + 1]
                    .map(|index| bitmap.linear_pixel(index).unwrap_or_default());
                let color = std::array::from_fn(|c| {
                    round_avg(round_avg(tl[c], bl[c]), round_avg(tr[c], br[c]))
                });
                output.put_pixel(dx, dy, Pixel(color));
                continue;
            }
            let mut sums = [0i16; 4];
            for sy in row..row + step {
                let start = sy * width + column;
                for index in start..start + step {
                    let pixel = bitmap.linear_pixel(index).unwrap_or_default();
                    for (sum, c) in sums.iter_mut().zip(pixel) {
                        *sum = sum.wrapping_add(i16::from(c));
                    }
                }
            }
            let color = sums.map(|c| (i64::from(c) / (step * step)) as u8);
            output.put_pixel(dx, dy, Pixel(color));
        }
    }
    Ok(())
}

fn size4(
    bitmap: &NativeRows<'_>,
    output: &mut Pixels,
    axes: ResizeAxes,
    mode: i64,
    version: u32,
) -> io::Result<()> {
    match (version, mode) {
        (290 | 500, 4) => box_reduce(
            bitmap,
            output,
            axes,
            ResizePass::for_host() == ResizePass::Worker,
        ),
        (290 | 500, 1..=3) => {
            legacy_size4(bitmap, output, axes, mode);
            Ok(())
        }
        (481 | 555, 1) => {
            fixed_quad(bitmap, output, axes, version == 481);
            Ok(())
        }
        _ => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("CGACT SIZE4={mode} for engine version {version}"),
        )),
    }
}

struct FixedGrid {
    base: i64,
    extent: i64,
    length: i64,
    before: i64,
    after: i64,
}

impl FixedGrid {
    fn new(axis: [i32; 3], preserve_fraction: bool) -> Self {
        let [start, end, length] = axis.map(i64::from);
        let extent = end - start;
        let fraction = if preserve_fraction {
            start % 100 * 256 / 100
        } else {
            0
        };
        let (before, after) = if length < extent {
            (fraction, 0)
        } else {
            (0, fraction)
        };
        Self {
            base: start / 100,
            extent,
            length,
            before,
            after,
        }
    }

    fn q(&self, i: i64, samples: i64, length: i64) -> i64 {
        let divisor = if length == 100 { 100 } else { length - 100 };
        self.extent * (i * (256 / samples) + self.before) / divisor + self.after
    }

    fn visible(&self, limit: i64) -> std::ops::Range<i64> {
        visible_span(self.length / 100, limit, |i| {
            self.base + (self.q(i, 1, self.length) >> 8)
        })
    }
}

fn fixed_quad(bitmap: &NativeRows<'_>, output: &mut Pixels, axes: ResizeAxes, erewhon: bool) {
    let (width, height) = bitmap.bitmap.size();
    let x = FixedGrid::new(axes.x, erewhon);
    let y = FixedGrid::new(axes.y, erewhon);
    let visible_x = x.visible(width);
    let sub_sample = |axis: &FixedGrid, i| {
        if erewhon {
            axis.q(i, 1, axis.length * 2)
        } else {
            axis.q(i, 2, axis.length)
        }
    };
    for dy in y.visible(height) {
        // 555 writes the lower row of each pair past the buffer that its
        // average reads, so the upper row counts twice (Drapri 0x42024a).
        let lower = if erewhon { 2 * dy + 1 } else { 2 * dy };
        let rows = [sub_sample(&y, 2 * dy), sub_sample(&y, lower)];
        for dx in visible_x.clone() {
            let columns = [2 * dx, 2 * dx + 1].map(|i| {
                let q = sub_sample(&x, i);
                let fraction = q & 255;
                let fraction = if erewhon && i < x.length / 100 {
                    ((5 * fraction - 128) / 4).clamp(0, 255)
                } else {
                    fraction
                };
                ((q >> 8) + x.base, fraction)
            });
            let [top, bottom] = rows.map(|t| {
                let row = (y.base + (t >> 8)) * width;
                columns.map(|(col, fx)| bilinear(bitmap, row + col, width, fx, t & 255))
            });
            // PAVGB averages top/bottom first, then averages left/right.
            let color = std::array::from_fn(|c| {
                round_avg(
                    round_avg(top[0][c], bottom[0][c]),
                    round_avg(top[1][c], bottom[1][c]),
                )
            });
            output.put_pixel(dx as u32, dy as u32, Pixel(color));
        }
    }
}

fn round_avg(a: u8, b: u8) -> u8 {
    (u16::from(a) + u16::from(b)).div_ceil(2) as u8
}

fn bilinear(bitmap: &NativeRows<'_>, start: i64, width: i64, x: i64, y: i64) -> [u8; 4] {
    let [tl, tr, bl, br] = [start, start + 1, start + width, start + width + 1]
        .map(|i| bitmap.linear_pixel(i).unwrap_or_default());
    let mix = |a: u8, b: u8, f| (i64::from(a) * (256 - f) + i64::from(b) * f) >> 8;
    std::array::from_fn(|c| {
        let top = mix(tl[c], tr[c], x);
        let bottom = mix(bl[c], br[c], x);
        ((top * (256 - y) + bottom * y) >> 8) as u8
    })
}

fn legacy_size4(bitmap: &NativeRows<'_>, output: &mut Pixels, axes: ResizeAxes, mode: i64) {
    let (width, height) = bitmap.bitmap.size();
    let (x, y) = bitmap.integer_axes(axes);
    let extent = |a: [i64; 3]| a[1] - a[0] + 1;
    if x[2] > extent(x) || y[2] > extent(y) {
        return;
    }
    let taps = if mode == 2 { 4 } else { 2 };
    let coordinate = |a: [i64; 3], i: i64| {
        if mode == 1 {
            (a[0] << 8) + (((i * 65536 / (taps * a[2])) * extent(a)) >> 8)
        } else {
            (a[0] + i * extent(a) / (taps * a[2])) << 8
        }
    };
    let columns = visible_span(x[2], width, |i| coordinate(x, i * taps) >> 8);
    let rows = visible_span(y[2], height, |i| coordinate(y, i * taps) >> 8);
    let tail = rows.end - 1;
    let end_x = columns.end - i64::from(mode == 1);
    let end_y = rows.end - if mode == 1 { 2 } else { 0 };
    let sse = ResizePass::for_host() == ResizePass::Worker;
    for dy in rows.start..end_y {
        let dest_y = bitmap.destination_y(output, dy as u32);
        for dx in columns.start..end_x {
            let get = |sx, sy| bitmap.linear_pixel(sy * width + sx).unwrap_or_default();
            let color = if dy == tail {
                let sx = coordinate(x, dx * taps) >> 8;
                let sx2 = coordinate(x, dx * taps + taps / 2) >> 8;
                let sy = coordinate(y, dy * taps) >> 8;
                let [a, b] = if mode == 3 {
                    // The final row uses the Y offset as bytes in SIZE4=3.
                    let row = y[0] * width * 4 + sy - y[0];
                    [
                        bitmap.unaligned_pixel(row + sx * 4),
                        bitmap.unaligned_pixel(row + sx2 * 4),
                    ]
                } else {
                    [get(sx, sy), get(sx2, sy)]
                };
                std::array::from_fn(|c| ((u16::from(a[c]) + u16::from(b[c])) >> 1) as u8)
            } else {
                let mut sum = [0i64; 4];
                let mut avg = [0; 4];
                for sy in 0..taps {
                    let qy = coordinate(y, dy * taps + sy);
                    for sx in 0..2 {
                        let qx = coordinate(x, dx * taps + sx * (taps / 2));
                        let (x, y) = (qx >> 8, qy >> 8);
                        let value = if mode == 1 {
                            bilinear(bitmap, y * width + x, width, qx & 255, qy & 255)
                        } else {
                            get(x, y)
                        };
                        for (sum, c) in sum.iter_mut().zip(value) {
                            *sum += i64::from(c);
                        }
                        if sx + sy == 0 {
                            avg = value;
                        } else if mode == 3 && sse {
                            avg = std::array::from_fn(|c| round_avg(avg[c], value[c]));
                        }
                    }
                }
                if mode == 3 && sse {
                    avg
                } else {
                    sum.map(|c| (c / (2 * taps)) as u8)
                }
            };
            output.put_pixel(dx as u32, dest_y, Pixel(color));
        }
    }
}

fn lanczos(bitmap: &NativeRows<'_>, output: &mut Pixels, reflect: bool) {
    let (width, height) = bitmap.bitmap.size();
    let rows: Vec<_> = lanczos_weights(height, output.height().into(), reflect).collect();
    let columns = lanczos_weights(width, output.width().into(), reflect);
    // One output column at a time. The engine filters a whole bitmap of the
    // new width and the old height first, which can pass the bitmap limit.
    for (x, weights) in columns.enumerate() {
        let column: Vec<_> = (0..height)
            .map(|y| {
                let get = |src| bitmap.linear_pixel(y * width + src).unwrap_or_default();
                weighted(&weights, get, reflect)
            })
            .collect();
        for (y, weights) in rows.iter().enumerate() {
            let get = |src| column.get(src as usize).copied().unwrap_or_default();
            output.put_pixel(x as u32, y as u32, Pixel(weighted(weights, get, reflect)));
        }
    }
}

fn lanczos_weights(
    source: i64,
    length: i64,
    reflect: bool,
) -> impl Iterator<Item = Vec<(i64, i32)>> {
    let scale = if source == 1 {
        length as f64
    } else {
        (length - 1) as f64 / (source - 1) as f64
    };
    (0..length).map(move |i| {
        if scale == 0.0 || source == 0 {
            return Vec::new();
        }
        let center = i as f64 / scale;
        let radius = 2.0 / scale;
        let start = (center - radius).floor() as i64;
        let end = (center + radius).ceil() as i64;
        (start..=end)
            .filter_map(|j| {
                let index = if !reflect {
                    j
                } else if j >= source {
                    2 * source - 1 - j
                } else {
                    j.abs()
                };
                let distance = (center - j as f64) * scale;
                let weight = (65536.0 * scale * lanczos2(distance)) as i32;
                (reflect || (0..source).contains(&index)).then_some((index, weight))
            })
            .collect()
    })
}

const ENGINE_PI: f64 = f64::from_bits(0x4009_21fb_5441_1744);

fn rotate_rows(bitmap: &NativeRows<'_>, output: &mut Pixels, angle: i64, second: bool) {
    let (width, height) = bitmap.bitmap.size();
    let (cx, cy) = (width / 2, height / 2);
    let (sin, cos) = (angle as f64 * ENGINE_PI / 180.0).sin_cos();
    let s = (sin * 65536.0) as i64;
    let c = (cos * 65536.0) as i64;
    let corner = |x: i64, y: i64| {
        let (x, y) = ((x - cx) as f64, (y - cy) as f64);
        (
            (cx as f64 + x * cos - y * sin) as i64,
            (cy as f64 + x * sin + y * cos) as i64,
        )
    };
    let quarter_turn = angle % 90 == 0;
    let corners = if angle % 180 < 90 {
        [corner(0, 0), corner(width - 1, height - 1)]
    } else {
        [corner(width - 1, 0), corner(0, height - 1)]
    };
    for y in 0..height {
        let (left, right) = if quarter_turn {
            (cx - cy, cx + cy)
        } else {
            let offset = i64::from(!second);
            let edge = |(x0, y0): (i64, i64)| {
                let delta = height - y0 - y;
                let edges = (x0 - delta * s / c, x0 + delta * c / s);
                if angle < 180 {
                    edges
                } else {
                    (edges.1, edges.0)
                }
            };
            let [a, b] = corners.map(edge);
            (a.0.max(b.1) + 1 + offset, a.1.min(b.0) + offset)
        };
        let left = left.clamp(0, width);
        let right = right.clamp(0, width - 1);
        for x in left..right {
            let sx = (cx << 16) + (x - cx) * c - (y - cy) * s;
            let sy = (cy << 16) + (x - cx) * s + (y - cy) * c;
            let pixel = if second && !quarter_turn {
                // The second routine truncates and addresses the linear buffer directly.
                bitmap.linear_pixel((sy / 65536) * width + sx / 65536)
            } else {
                let (sx, sy) = (sx >> 16, sy >> 16);
                if second {
                    bitmap.linear_pixel(sy * width + sx)
                } else {
                    bitmap.bitmap.pixel((sx, bitmap.source_y(sy)))
                }
            };
            if let Some(color) = pixel {
                let dest_y = bitmap.destination_y(output, y as u32);
                output.put_pixel(x as u32, dest_y, Pixel(color));
            }
        }
    }
}

fn sinc(x: f64, pi: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        let p = x * pi;
        p.sin() / p
    }
}

fn lanczos2(x: f64) -> f64 {
    let pi = f64::from(std::f32::consts::PI);
    if x.abs() < 2.0 {
        sinc(x, pi) * sinc(x * 0.5, pi)
    } else {
        0.0
    }
}

fn weighted(weights: &[(i64, i32)], get: impl Fn(i64) -> [u8; 4], snap_alpha: bool) -> [u8; 4] {
    let mut value = [0i32; 4];
    let mut total = 1i32;
    for &(i, weight) in weights {
        total = total.wrapping_add(weight);
        for (sum, c) in value.iter_mut().zip(get(i)) {
            *sum = sum.wrapping_add(i32::from(c).wrapping_mul(weight));
        }
    }
    if total == 0 {
        return [0; 4];
    }
    let mut color = value.map(|c| c.wrapping_div(total).clamp(0, 255) as u8);
    if snap_alpha && color[3] > 252 {
        color[3] = 255;
    }
    color
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: u32, rows: &[u8]) -> Bitmap {
        Bitmap::from(Pixels::from_fn(width, rows.len() as u32 / width, |x, y| {
            Pixel([rows[(y * width + x) as usize], 3, 20, 255])
        }))
    }

    fn pixels(bitmap: &Bitmap) -> Vec<[u8; 4]> {
        let (width, height) = bitmap.size();
        (0..height)
            .flat_map(|y| (0..width).map(move |x| bitmap.pixel((x, y)).unwrap()))
            .collect()
    }

    #[test]
    fn cubic_uses_truncated_taps_and_linear_native_rows() {
        let source = image(3, &[10, 60, 110, 150, 30, 210, 100, 205, 243]);
        // F* is truncated here. At (1,1) the X taps are [-12,76,228,-36].
        // The Y weight of 255 changes them to [-11,75,227,-35]. The first
        // tap reads 110 at the end of the preceding row.
        let enlarged = source
            .resampled(
                ResizeAxes {
                    x: [24, 239, 481],
                    y: [12, 207, 347],
                },
                ResizeFilter::Size3,
                481,
            )
            .unwrap();
        assert_eq!(enlarged.size(), (4, 3));
        assert_eq!(enlarged.pixel((1, 1)), Some([37, 3, 20, 255]));
        assert_eq!(enlarged.pixel((1, 0)), Some([39, 3, 20, 255]));
    }

    #[test]
    fn box_half_rounds_up_on_sse_and_247_uses_the_integer_box() {
        let source = image(2, &[0, 0, 1, 7]);
        let axes = ResizeAxes {
            x: [0, 100, 100],
            y: [0, 100, 100],
        };
        let rows = NativeRows {
            bitmap: &source,
            bottom_up: false,
        };
        let early = source.resampled(axes, ResizeFilter::Size3, 247).unwrap();
        let mut output = Pixels::new(1, 1);
        box_reduce(&rows, &mut output, axes, true).unwrap();
        // Vertical PAVGB is [1,4] followed by a horizontal PAVGB of 3.
        // The integer box returns 2 and the bottom-up cubic would return 1.
        assert_eq!(output.get_pixel(0, 0).0, [3, 3, 20, 255]);
        assert_eq!(early.pixel((0, 0)), Some([2, 3, 20, 255]));
        let modern = source.resampled(axes, ResizeFilter::Size4(4), 500).unwrap();
        assert_eq!(
            modern.pixel((0, 0)).unwrap()[0],
            if ResizePass::for_host() == ResizePass::Worker {
                3
            } else {
                2
            }
        );
    }

    #[test]
    fn large_box_wraps_its_signed_channel_accumulator() {
        let source = Bitmap::solid(12, 12, [255, 7, 10, 255]).unwrap();
        let axes = ResizeAxes {
            x: [0, 1100, 100],
            y: [0, 1100, 100],
        };
        let reduced = source.resampled(axes, ResizeFilter::Size4(4), 290).unwrap();
        // 144 * 255 wraps to -28816, which divides to -200. The store is one byte.
        assert_eq!(reduced.pixel((0, 0)), Some([56, 7, 10, 56]));
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "filters 17 million pixels")]
    fn size5_does_not_need_a_tall_intermediate_bitmap() {
        // 2100 columns of 8192 rows would pass the 64 MiB bitmap limit.
        let source = Bitmap::solid(1400, 8192, [7, 77, 177, 255]).unwrap();
        let axes = ResizeAxes {
            x: [0, 139_900, 210_000],
            y: [0, 819_100, 200],
        };
        for version in [481, 555] {
            let resized = source
                .resampled(axes, ResizeFilter::Size5, version)
                .unwrap();
            // Each pass divides by one more than the sum of its weights.
            assert_eq!(resized.size(), (2100, 2));
            assert_eq!(resized.pixel((1050, 0)).unwrap()[..3], [5, 75, 175]);
        }
    }

    #[test]
    fn fixed_quad_uses_different_subpixel_grids_in_481_and_555() {
        let source = image(
            5,
            &[
                10, 60, 110, 33, 91, 150, 30, 210, 42, 99, 100, 205, 243, 115, 73, 25, 146, 52,
                109, 135,
            ],
        );
        let axes = ResizeAxes {
            x: [0, 200, 200],
            y: [0, 200, 200],
        };
        let get = |version| {
            let resized = source
                .resampled(axes, ResizeFilter::Size4(1), version)
                .unwrap();
            pixels(&resized)
                .into_iter()
                .map(|p| p[0])
                .collect::<Vec<_>>()
        };
        // 481 uses q=[0,170,341,512], and sharpens the first two X values.
        // 555 uses q=[0,256,512,768], and preserves their fractions.
        assert_eq!(get(481), [54, 112, 127, 203]);
        // It averages only the upper row of each pair, (10+60+1)/2 first.
        assert_eq!(get(555), [35, 72, 153, 179]);
    }

    #[test]
    fn fixed_quad_moves_the_481_fraction_and_keeps_the_upper_drapri_row() {
        let bigger = FixedGrid::new([325, 725, 500], true);
        let smaller = FixedGrid::new([325, 825, 351], true);
        assert_eq!((bigger.base, bigger.q(1, 1, 1000)), (3, 177));
        assert_eq!((smaller.base, smaller.q(1, 1, 702)), (3, 265));
        let source = image(
            5,
            &[
                10, 60, 110, 33, 91, 150, 30, 210, 42, 99, 100, 205, 243, 115, 73,
            ],
        );
        let axes = ResizeAxes {
            x: [0, 200, 200],
            y: [0, 200, 200],
        };
        let drapri = source.resampled(axes, ResizeFilter::Size4(1), 555).unwrap();
        // Destination row 1 reads row 2, giving (100+205+1)/2.
        assert_eq!(drapri.pixel((0, 1)), Some([153, 3, 20, 255]));
    }

    #[test]
    fn erewhon_size4_sharpens_the_first_half_of_the_x_sample_table() {
        let source = image(3, &[0, 255, 0, 0, 255, 0]);
        let axes = ResizeAxes {
            x: [0, 100, 200],
            y: [0, 0, 100],
        };
        let output = source.resampled(axes, ResizeFilter::Size4(1), 481).unwrap();
        // The second sub-sample's X weight is 85. Its table value is 74,
        // giving floor(255*74/256)=73 and the rounded average of 37.
        assert_eq!(output.pixel((0, 0)), Some([37, 3, 20, 255]));
    }

    #[test]
    fn older_size4_options_use_their_own_sampling_and_last_rows() {
        let source = image(6, &(1..=36).collect::<Vec<_>>());
        let axes = ResizeAxes {
            x: [0, 500, 300],
            y: [0, 500, 300],
        };
        let bilinear = source.resampled(axes, ResizeFilter::Size4(1), 500).unwrap();
        assert_eq!(
            pixels(&bilinear)
                .into_iter()
                .map(|p| p[0])
                .collect::<Vec<_>>(),
            [3, 5, 0, 0, 0, 0, 0, 0, 0]
        );

        let source = image(
            6,
            &[
                10, 20, 240, 30, 40, 90, 50, 100, 200, 70, 80, 99, 90, 120, 250, 130, 140, 70, 150,
                160, 210, 170, 180, 87,
            ],
        );
        let axes = ResizeAxes {
            x: [0, 500, 200],
            y: [0, 300, 200],
        };
        let eight = source.resampled(axes, ResizeFilter::Size4(2), 500).unwrap();
        let four = source.resampled(axes, ResizeFilter::Size4(3), 500).unwrap();
        assert_eq!(eight.pixel((0, 0)), Some([45, 3, 20, 255]));
        assert_eq!(eight.pixel((0, 1)), Some([105, 3, 20, 255]));
        let first = if ResizePass::for_host() == ResizePass::Worker {
            67
        } else {
            45
        };
        assert_eq!(four.pixel((0, 0)), Some([first, 3, 20, 255]));
        // This row reads BGRA starting two bytes into the first sample.
        assert_eq!(four.pixel((0, 1)), Some([20, 255, 15, 3]));
    }

    #[test]
    fn euphoria_size5_uses_its_nonseparable_five_by_five_window() {
        let source = image(3, &[10, 60, 110, 150, 30, 210, 100, 205, 243]);
        let axes = ResizeAxes {
            x: [24, 239, 481],
            y: [12, 207, 347],
        };
        let output = source.resampled(axes, ResizeFilter::Size5, 500).unwrap();
        // The horizontal weights are [-4,-4,60,224,-21]. At y=0 the
        // only nonzero vertical weight is 256 and the negative indices skip.
        assert_eq!(output.pixel((1, 0)), Some([44, 3, 20, 255]));
        assert_eq!(output.pixel((1, 1)), Some([41, 3, 20, 255]));
    }

    #[test]
    fn lanczos_uses_whole_source_and_versioned_edges_and_alpha() {
        let source = image(
            5,
            &[
                10, 60, 110, 33, 91, 150, 30, 210, 42, 99, 100, 205, 243, 115, 73, 25, 146, 52,
                109, 135, 80, 240, 47, 186, 66,
            ],
        );
        // S=5, D=3 gives q=1/2. The signed nonzero weights at d=0 are
        // 32768 for the center, 18781 for the neighbours at ±1, and -2086 at ±3.
        // Crop operands are ignored by both native paths.
        let axes = ResizeAxes {
            x: [100, 100, 300],
            y: [210, 220, 300],
        };
        let get = |version| {
            pixels(
                &source
                    .resampled(axes, ResizeFilter::Size5, version)
                    .unwrap(),
            )
        };
        let erewhon = get(481);
        let drapri = get(555);
        assert_eq!(
            erewhon.iter().map(|p| p[0]).collect::<Vec<_>>(),
            [56, 90, 71, 111, 148, 93, 110, 119, 112]
        );
        assert_eq!(
            drapri.iter().map(|p| p[0]).collect::<Vec<_>>(),
            [62, 100, 74, 120, 151, 91, 145, 119, 105]
        );
        assert!(erewhon.iter().all(|p| p[3] == 253));
        assert!(drapri.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn rotation_preserves_extent_and_uses_degree_mode_and_row_orientation() {
        let source = image(4, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
        let quarter = source.rotated(1, 360_000_090, 555).unwrap();
        assert_eq!(quarter.size(), (4, 3));
        assert_eq!(
            pixels(&quarter)
                .into_iter()
                .map(|p| p[0])
                .collect::<Vec<_>>(),
            [0, 4, 8, 0, 0, 3, 7, 0, 0, 2, 6, 0]
        );
        assert_eq!(quarter.pixel((0, 0)), Some([0; 4]));
        let flipped = source.rotated(1, 180, 481).unwrap();
        assert_eq!(pixels(&flipped)[0], [12, 3, 20, 255]);

        let portrait = image(3, &(1..=12).collect::<Vec<_>>());
        let turned = portrait.rotated(1, 90, 481).unwrap();
        assert_eq!(turned.pixel((0, 1)).unwrap()[0], 6);
        assert_eq!(turned.pixel((1, 1)).unwrap()[0], 9);
        assert_eq!(turned.pixel((2, 1)).unwrap()[0], 0);

        let source = image(7, &(1..=42).collect::<Vec<_>>());
        let regular = source.rotated(1, 37, 481).unwrap();
        let tight = source.rotated(2, 37, 481).unwrap();
        let legacy = source.rotated(2, 36_037, 290).unwrap();
        // Degree 37 gives 16.16 cosine/sine 52339 and 39440. The wider
        // mode-1 scan draws x=5 on native row 2 while mode 2 starts at x=3.
        assert_eq!(regular.pixel((5, 2)).unwrap()[0], 27);
        assert_eq!(tight.pixel((5, 2)).unwrap()[0], 0);
        assert_eq!(tight.pixel((3, 2)).unwrap()[0], 18);
        assert_eq!(legacy.pixel((2, 0)).unwrap()[0], 15);
    }
}
