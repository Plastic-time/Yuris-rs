use std::io;
use std::sync::Arc;
use yuris_core::x87::Precision;

use crate::{Bitmap, Pixel, Pixels, ResizeAxes, ResizePass, dimensions, surface};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResizeFilter {
    Size2Alt,
    Size3,
    Size3Alt,
    Size4(i64),
    Size5,
    Unwritten,
}

impl Bitmap {
    pub fn resampled(
        &self,
        axes: ResizeAxes,
        filter: ResizeFilter,
        version: u32,
    ) -> io::Result<Self> {
        self.resampled_with_backing(axes, filter, version, None)
    }

    pub fn resampled_with_backing(
        &self,
        axes: ResizeAxes,
        filter: ResizeFilter,
        version: u32,
        retained: Option<&Self>,
    ) -> io::Result<Self> {
        if filter == ResizeFilter::Size2Alt && version == 247 {
            return self.resized_legacy_horizontal(axes);
        }
        let width = i64::from(axes.x[2] / 100);
        let height = i64::from(axes.y[2] / 100);
        dimensions(width, height)?;
        let bitmap = NativeRows {
            bitmap: self,
            bottom_up: version < 300,
        };
        let alpha = self.has_alpha();
        // A cleared inverse alpha plane is opaque.
        let blank = [0, 0, 0, if version == 247 { 255 } else { 0 }];
        let retained = match filter {
            ResizeFilter::Size4(1..=3) if matches!(version, 290 | 500) => retained,
            ResizeFilter::Size5 if version == 290 => retained,
            ResizeFilter::Unwritten => retained,
            _ => None,
        };
        let mut pixels = retained_surface((width, height), blank, bitmap.bottom_up, retained)?;
        match filter {
            ResizeFilter::Size3 if version == 247 => {
                box_reduce(&bitmap, &mut pixels, axes, false, true)?
            }
            ResizeFilter::Size3 => reconstruct(&bitmap, &mut pixels, axes, 1, 256, cubic_weights),
            ResizeFilter::Size3Alt if version == 247 => {
                dib_corner_average(&bitmap, &mut pixels, axes)
            }
            ResizeFilter::Size4(mode) => size4(&bitmap, &mut pixels, axes, mode, version)?,
            ResizeFilter::Size5 if version == 290 => {
                clear_size5_margins(&bitmap, &mut pixels, axes)
            }
            ResizeFilter::Size5 if version == 247 => {}
            ResizeFilter::Size5 if version == 500 => {
                reconstruct(&bitmap, &mut pixels, axes, 2, 1, sinc_weights);
            }
            ResizeFilter::Size5 => lanczos(&bitmap, &mut pixels, version >= 555),
            ResizeFilter::Size2Alt | ResizeFilter::Size3Alt | ResizeFilter::Unwritten => {}
        }
        if version == 247 && !alpha {
            for pixel in pixels.pixels_mut() {
                pixel[3] = 255;
            }
        }
        Ok(Self::Image {
            pixels: Arc::new(pixels),
            alpha: Some(alpha),
        })
    }

    pub fn rotated(&self, mode: i64, set: i64, version: u32) -> io::Result<Self> {
        self.rotated_with_backing(mode, set, version, None)
    }

    pub fn rotated_bilinear(
        &self,
        set: i64,
        version: u32,
        retained: Option<&Self>,
    ) -> io::Result<Self> {
        if version == 247 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "CGACT ROTATION2 for engine version 247",
            ));
        }
        self.rotate_bitmap(Rotation::Bilinear, set, version, retained)
    }

    pub fn rotated_with_backing(
        &self,
        mode: i64,
        set: i64,
        version: u32,
        retained: Option<&Self>,
    ) -> io::Result<Self> {
        let rotation = match mode {
            1 => Rotation::Nearest,
            2 => Rotation::LinearIndex,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("CGACT ROTATION={mode}"),
                ));
            }
        };
        self.rotate_bitmap(rotation, set, version, retained)
    }

    fn rotate_bitmap(
        &self,
        rotation: Rotation,
        set: i64,
        version: u32,
        retained: Option<&Self>,
    ) -> io::Result<Self> {
        let angle = i64::from(set as i32 % 360);
        let (width, height) = self.size();
        let retained = retained.filter(|target| {
            let (target_width, target_height) = target.size();
            width * height == target_width * target_height
        });
        let output_size = retained.map_or((width, height), Self::size);
        let alpha = self.has_alpha() || version != 247 && angle % 180 != 0;
        let dib = version == 247;
        if width == 0 || height == 0 || angle == 0 && output_size == (width, height) {
            let mut output = self.clone();
            if dib && !alpha {
                for pixel in output.pixels_mut()?.pixels_mut() {
                    pixel[3] = 255;
                }
            }
            return Ok(output);
        }
        let bitmap = NativeRows {
            bitmap: self,
            bottom_up: version < 300,
        };
        if dib {
            let pixels = rotate_dib(&bitmap, output_size, retained, angle, rotation, alpha)?;
            return Ok(Self::with_native_alpha(pixels, alpha));
        }
        let blank = [0, 0, 0, if alpha { 0 } else { 255 }];
        let backing = match angle {
            0 => Some(self),
            180 => None,
            _ => retained,
        };
        let mut pixels = retained_surface((width, height), blank, bitmap.bottom_up, backing)?;
        match angle {
            180 => {
                for y in 0..height {
                    for x in 0..width {
                        let color = self.pixel((width - 1 - x, height - 1 - y)).unwrap_or(blank);
                        pixels.put_pixel(x as u32, y as u32, Pixel(color));
                    }
                }
            }
            1..=359 => rotate_rows(&bitmap, &mut pixels, angle, rotation, blank, version),
            _ => {}
        }
        if output_size != (width, height) {
            let working = Self::with_native_alpha(pixels, alpha);
            pixels = retained_surface(output_size, blank, bitmap.bottom_up, Some(&working))?;
        }
        Ok(Self::Image {
            pixels: Arc::new(pixels),
            alpha: Some(alpha),
        })
    }
}

/// A reused native surface keeps its linear bytes when the logical stride changes.
fn retained_surface(
    (width, height): (i64, i64),
    blank: [u8; 4],
    bottom_up: bool,
    retained: Option<&Bitmap>,
) -> io::Result<Pixels> {
    let mut output = surface(width, height, blank)?;
    if let Some(retained) = retained {
        let source = NativeRows {
            bitmap: retained,
            bottom_up,
        };
        let (old_width, old_height) = retained.size();
        for index in 0..(width * height).min(old_width * old_height) {
            if let Some(color) = source.linear_pixel(index) {
                let row = source.destination_y(&output, (index / width) as u32);
                output.put_pixel((index % width) as u32, row, Pixel(color));
            }
        }
    }
    Ok(output)
}

fn dib_pitch(width: i64) -> i64 {
    (3 * width + 3) & !3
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
        // A shrunk bitmap can keep more pixels than it has.
        if let Bitmap::Image { pixels, .. } = self.bitmap
            && !self.bottom_up
        {
            return pixels.as_raw().as_chunks().0.get(index as usize).copied();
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

    fn dib_byte(&self, offset: i64, alpha: bool) -> Option<u8> {
        let pitch = dib_pitch(self.bitmap.size().0);
        if pitch == 0 {
            return None;
        }
        let row = offset.div_euclid(pitch);
        let col = offset.rem_euclid(pitch);
        let pixel = self.bitmap.pixel((col / 3, self.source_y(row)))?;
        Some(pixel[if alpha { 3 } else { 2 - (col % 3) as usize }])
    }

    fn dib_color(&self, offset: i64) -> [u8; 4] {
        std::array::from_fn(|c| self.dib_byte(offset + [2, 1, 0, 2][c], c == 3).unwrap_or(0))
    }

    fn dib_filter_sample(&self, offset: i64) -> [u8; 4] {
        let mut color = self.dib_color(offset);
        color[3] = self.dib_byte(offset, true).map_or(0, |alpha| 255 - alpha);
        color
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

fn clear_size5_margins(bitmap: &NativeRows<'_>, output: &mut Pixels, axes: ResizeAxes) {
    let (width, height) = bitmap.bitmap.size();
    let (x, y) = bitmap.integer_axes(axes);
    let span = |[start, end, length]: [i64; 3], limit| {
        visible_span(length, limit, |i| {
            let q = (((i * 65536 / length) * (end - start + 1)) >> 8) as u32;
            start + i64::from(q >> 8)
        })
    };
    let columns = span(x, width);
    let rows = span(y, height);
    let last_row = i64::from(output.height()) - 1;
    for (dx, dy, pixel) in output.enumerate_pixels_mut() {
        if !columns.contains(&i64::from(dx)) || !rows.contains(&(last_row - i64::from(dy))) {
            *pixel = Pixel([0; 4]);
        }
    }
}

fn dib_corner_average(bitmap: &NativeRows<'_>, output: &mut Pixels, axes: ResizeAxes) {
    let (width, _) = bitmap.bitmap.size();
    let (x, y) = bitmap.integer_axes(axes);
    let step = width / i64::from(output.width());
    let pitch = dib_pitch(width);
    for dy in 0..output.height() {
        let row = y[0] + i64::from(dy) * step;
        let dest_y = bitmap.destination_y(output, dy);
        for dx in 0..output.width() {
            let column = x[0] + i64::from(dx) * step;
            let offset = row * pitch + column * 3;
            let other = offset + pitch + (step - 1) * 3;
            let [a, b] = [offset, other].map(|offset| bitmap.dib_filter_sample(offset));
            let mut color = std::array::from_fn(|channel| {
                ((u16::from(a[channel]) + u16::from(b[channel])) >> 1) as u8
            });
            color[3] = 255 - color[3];
            output.put_pixel(dx, dest_y, Pixel(color));
        }
    }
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
    dib: bool,
) -> io::Result<()> {
    let width = bitmap.bitmap.size().0;
    let (x, y) = bitmap.integer_axes(axes);
    let step = width / i64::from(output.width());
    if step == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "CGACT box filter cannot enlarge",
        ));
    }
    let (stride, pixel_size) = if dib {
        (dib_pitch(width), 3)
    } else {
        (width, 1)
    };
    let read = |offset| {
        if dib {
            bitmap.dib_filter_sample(offset)
        } else {
            bitmap.linear_pixel(offset).unwrap_or_default()
        }
    };
    for dy in 0..output.height() {
        let row = y[0] + i64::from(dy) * step;
        let dy = bitmap.destination_y(output, dy);
        for dx in 0..output.width() {
            let column = x[0] + i64::from(dx) * step;
            let offset = row * stride + column * pixel_size;
            if step == 2 && sse_half {
                let [tl, tr, bl, br] =
                    [offset, offset + 1, offset + stride, offset + stride + 1].map(read);
                let color = std::array::from_fn(|c| {
                    round_avg(round_avg(tl[c], bl[c]), round_avg(tr[c], br[c]))
                });
                output.put_pixel(dx, dy, Pixel(color));
                continue;
            }
            let mut sums = [0i16; 4];
            for sy in row..row + step {
                for sx in column..column + step {
                    let pixel = read(sy * stride + sx * pixel_size);
                    for (sum, c) in sums.iter_mut().zip(pixel) {
                        *sum = sum.wrapping_add(i16::from(c));
                    }
                }
            }
            let mut color = sums.map(|c| (i64::from(c) / (step * step)) as u8);
            if dib {
                color[3] = 255 - color[3];
            }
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
            false,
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
    let columns: Vec<_> = visible_x
        .map(|dx| {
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
            (dx, columns)
        })
        .collect();
    for dy in y.visible(height) {
        // 555 writes the lower row of each pair past the buffer that its
        // average reads, so the upper row counts twice (Drapri 0x42024a).
        let lower = if erewhon { 2 * dy + 1 } else { 2 * dy };
        let rows = [sub_sample(&y, 2 * dy), sub_sample(&y, lower)];
        for &(dx, columns) in &columns {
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
    interpolate_quad([tl, tr, bl, br], x, y)
}

fn interpolate_quad([tl, tr, bl, br]: [[u8; 4]; 4], x: i64, y: i64) -> [u8; 4] {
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
    let blank = Pixel([0; 4]);
    if columns.is_empty() || rows.is_empty() {
        for pixel in output.pixels_mut() {
            *pixel = blank;
        }
        return;
    }
    for dy in (0..rows.start).chain(rows.end..y[2]) {
        let dy = bitmap.destination_y(output, dy as u32);
        for dx in 0..output.width() {
            output.put_pixel(dx, dy, blank);
        }
    }
    let tail = rows.end - 1;
    let end_x = columns.end - i64::from(mode == 1);
    let end_y = rows.end - if mode == 1 { 2 } else { 0 };
    let sse = ResizePass::for_host() == ResizePass::Worker;
    for dy in rows.start..end_y {
        let dest_y = bitmap.destination_y(output, dy as u32);
        for dx in (0..columns.start).chain(columns.end..x[2]) {
            output.put_pixel(dx as u32, dest_y, blank);
        }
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rotation {
    Nearest,
    LinearIndex,
    Bilinear,
}

struct RotationRow {
    y: i64,
    columns: std::ops::Range<i64>,
    source_x: i64,
    source_y: i64,
    cosine: i64,
    sine: i64,
    quarter_turn: bool,
}

impl RotationRow {
    fn source_at(&self, x: i64) -> (i64, i64) {
        (
            self.source_x + x * self.cosine,
            self.source_y + x * self.sine,
        )
    }
}

fn rotation_spans(
    (width, height): (i64, i64),
    angle: i64,
    rotation: Rotation,
    precision: Precision,
    mut draw: impl FnMut(RotationRow),
) {
    let (cx, cy) = (width / 2, height / 2);
    // The signed angle is reduced to degrees before this path. Bitmap extents
    // and every PC24 intermediate here fit binary64's exponent range.
    let (sin, cos) = precision
        .div(precision.mul(angle as f64, ENGINE_PI), 180.0)
        .sin_cos();
    let s = precision.mul(sin, 65536.0) as i64;
    let c = precision.mul(cos, 65536.0) as i64;
    let corner = |x: i64, y: i64| {
        let (x, y) = ((x - cx) as f64, (y - cy) as f64);
        (
            precision.sub(
                precision.add(cx as f64, precision.mul(x, cos)),
                precision.mul(y, sin),
            ) as i64,
            if precision == Precision::Bits53 {
                (cy as f64 + x * sin + y * cos) as i64
            } else {
                precision.add(
                    precision.add(cy as f64, precision.mul(y, cos)),
                    precision.mul(x, sin),
                ) as i64
            },
        )
    };
    let quarter_turn = angle % 90 == 0;
    let second = rotation == Rotation::LinearIndex;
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
        draw(RotationRow {
            y,
            columns: left.max(0)..right.min(width - 1),
            source_x: (cx << 16) - cx * c - (y - cy) * s,
            source_y: (cy << 16) - cx * s + (y - cy) * c,
            cosine: c,
            sine: s,
            quarter_turn,
        });
    }
}

fn rotate_rows(
    bitmap: &NativeRows<'_>,
    output: &mut Pixels,
    angle: i64,
    rotation: Rotation,
    blank: [u8; 4],
    version: u32,
) {
    let (width, height) = bitmap.bitmap.size();
    let direct = |x, y| {
        let index = y * width + x;
        // The 32-bit raster allocation includes another row and pixel.
        bitmap
            .linear_pixel(index)
            .or((width * height..=width * (height + 1))
                .contains(&index)
                .then_some([0; 4]))
    };
    let read = |x, y| bitmap.bitmap.pixel((x, bitmap.source_y(y)));
    let mut cleared = 0;
    // The 500 bilinear selector has no closed native dispatch chain yet.
    // Retain that pre-existing model while changing the proved two routines.
    let precision = if rotation == Rotation::Bilinear {
        Precision::Bits53
    } else {
        Precision::main_thread(version)
    };
    rotation_spans((width, height), angle, rotation, precision, |row| {
        let clear_edges = rotation != Rotation::LinearIndex || row.quarter_turn;
        let dest_y = bitmap.destination_y(output, row.y as u32);
        let (left, right) = (row.columns.start, row.columns.end);
        if clear_edges {
            clear_rotation_span(bitmap, output, row.y, 0..left, (blank, &mut cleared));
        }
        for x in row.columns.clone() {
            let (sx, sy) = row.source_at(x);
            let pixel = match rotation {
                Rotation::LinearIndex if row.quarter_turn => direct(sx >> 16, sy >> 16),
                // The second routine truncates and addresses the linear buffer directly.
                Rotation::LinearIndex => direct(sx / 65536, sy / 65536),
                Rotation::Bilinear if !row.quarter_turn => {
                    rotate_bilinear(sx, sy, row.cosine.abs(), row.sine.abs(), read)
                }
                _ => read(sx >> 16, sy >> 16),
            };
            if let Some(color) = pixel {
                output.put_pixel(x as u32, dest_y, Pixel(color));
            }
        }
        if clear_edges {
            // The native suffix starts at the running destination pointer.
            // An empty span can still clear pixels on the following row.
            let end = left.max(right);
            let span = end..end + width - right;
            clear_rotation_span(bitmap, output, row.y, span, (blank, &mut cleared));
        }
    });
}

/// The spans of one row reach from its start into later rows without a gap,
/// and those rows are drawn afterwards. What lies between the next row and
/// `cleared` is blank already.
fn unclear_parts(
    span: std::ops::Range<i64>,
    next_row: i64,
    cleared: &mut i64,
) -> [std::ops::Range<i64>; 2] {
    let later = span.start.max(next_row).max(*cleared)..span.end;
    *cleared = span.end.max(*cleared);
    [span.start..span.end.min(next_row), later]
}

fn clear_rotation_span(
    bitmap: &NativeRows<'_>,
    output: &mut Pixels,
    y: i64,
    columns: std::ops::Range<i64>,
    (blank, cleared): ([u8; 4], &mut i64),
) {
    let width = i64::from(output.width());
    let start = y * width + columns.start;
    let end = (y * width + columns.end).min(width * i64::from(output.height()));
    for index in unclear_parts(start..end, (y + 1) * width, cleared)
        .into_iter()
        .flatten()
    {
        let row = bitmap.destination_y(output, (index / width) as u32);
        output.put_pixel((index % width) as u32, row, Pixel(blank));
    }
}

fn rotate_dib(
    source: &NativeRows<'_>,
    destination_size: (i64, i64),
    retained: Option<&Bitmap>,
    angle: i64,
    rotation: Rotation,
    alpha: bool,
) -> io::Result<Pixels> {
    let (width, height) = source.bitmap.size();
    dimensions(width, height)?;
    let (dest_width, dest_height) = destination_size;
    dimensions(dest_width, dest_height)?;
    let src_pitch = dib_pitch(width) as usize;
    let dst_pitch = dib_pitch(dest_width) as usize;
    let plane = |inverse_alpha| -> io::Result<Vec<u8>> {
        let source = rotation_dib_plane(Some(source.bitmap), (width, height), inverse_alpha)?;
        let backing = retained.filter(|bitmap| !inverse_alpha || bitmap.has_alpha());
        let mut output = rotation_dib_plane(backing, destination_size, inverse_alpha)?;
        let mut cleared = 0;
        match angle {
            0 => {
                // The identity path copies 3*width bytes on each padded row.
                for row in 0..height as usize {
                    let at = row * src_pitch;
                    let n = (width as usize * 3).min(output.len().saturating_sub(at));
                    if n != 0 {
                        output[at..at + n].copy_from_slice(&source[at..at + n]);
                    }
                }
            }
            180 => {
                for y in 0..height as usize {
                    for x in 0..width as usize {
                        let input =
                            (height as usize - 1 - y) * src_pitch + 3 * (width as usize - 1 - x);
                        let dest = y * src_pitch + 3 * x;
                        if let Some(out) = output.get_mut(dest..dest + 3) {
                            out.copy_from_slice(&source[input..input + 3]);
                        }
                    }
                }
            }
            1..=359 => rotation_spans((width, height), angle, rotation, Precision::Bits53, |row| {
                let clear_edges = rotation != Rotation::LinearIndex || row.quarter_turn;
                let base = row.y as usize * src_pitch;
                let next = base + src_pitch;
                let (left, right) = (row.columns.start, row.columns.end);
                if clear_edges {
                    clear_dib_span(&mut output, base, left, (next, &mut cleared));
                }
                for x in row.columns.clone() {
                    let (sx, sy) = row.source_at(x);
                    let input = if rotation == Rotation::LinearIndex && !row.quarter_turn {
                        sy / 65536 * src_pitch as i64 + sx / 65536 * 3
                    } else {
                        let (x, y) = (sx >> 16, sy >> 16);
                        if !(0..width).contains(&x) || !(0..height).contains(&y) {
                            continue;
                        }
                        y * src_pitch as i64 + 3 * x
                    };
                    let Ok(input) = usize::try_from(input) else {
                        continue;
                    };
                    let dest = base + x as usize * 3;
                    if let (Some(out), Some(pixel)) =
                        (output.get_mut(dest..dest + 3), source.get(input..input + 3))
                    {
                        out.copy_from_slice(pixel);
                    }
                }
                if clear_edges {
                    let start = base + 3 * left.max(right) as usize;
                    clear_dib_span(&mut output, start, width - right, (next, &mut cleared));
                }
            }),
            _ => {}
        }
        Ok(output)
    };
    let color = plane(false)?;
    let inverse_alpha = alpha.then(|| plane(true)).transpose()?;
    let mut output = surface(dest_width, dest_height, [0, 0, 0, 255])?;
    for (x, y, pixel) in output.enumerate_pixels_mut() {
        let at = (dest_height as usize - 1 - y as usize) * dst_pitch + 3 * x as usize;
        *pixel = Pixel([
            color[at + 2],
            color[at + 1],
            color[at],
            inverse_alpha.as_ref().map_or(255, |plane| 255 - plane[at]),
        ]);
    }
    Ok(output)
}

fn rotation_dib_plane(
    source: Option<&Bitmap>,
    (width, height): (i64, i64),
    inverse_alpha: bool,
) -> io::Result<Vec<u8>> {
    let pitch = dib_pitch(width) as usize;
    let length = height as usize * pitch + 4;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length).map_err(io::Error::other)?;
    bytes.resize(length, 0);
    if let Some(source) = source {
        for y in 0..height {
            for x in 0..width {
                let [r, g, b, a] = source.pixel((x, height - 1 - y)).unwrap_or_default();
                let at = y as usize * pitch + 3 * x as usize;
                let color = if inverse_alpha {
                    [255 - a; 3]
                } else {
                    [b, g, r]
                };
                bytes[at..at + 3].copy_from_slice(&color);
            }
        }
    }
    Ok(bytes)
}

fn clear_dib_span(
    output: &mut [u8],
    base: usize,
    pixels: i64,
    (next_row, cleared): (usize, &mut i64),
) {
    let end = (base + 3 * pixels as usize).min(output.len());
    for part in unclear_parts(base as i64..end as i64, next_row as i64, cleared) {
        if !part.is_empty() {
            output[part.start as usize..part.end as usize].fill(0);
        }
    }
}

fn rotate_bilinear(
    x: i64,
    y: i64,
    step_x: i64,
    step_y: i64,
    read: impl Fn(i64, i64) -> Option<[u8; 4]>,
) -> Option<[u8; 4]> {
    let (left, right) = (x >> 16, (x + step_x) >> 16);
    let (top, bottom) = (y >> 16, (y + step_y) >> 16);
    let samples = [
        read(left, top)?,
        read(right, top)?,
        read(left, bottom)?,
        read(right, bottom)?,
    ];
    Some(interpolate_quad(samples, (x >> 8) & 255, (y >> 8) & 255))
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
    fn pixels_left_behind_by_a_shrink_are_not_sampled() {
        let rows: Vec<u8> = (0..16).map(|value| value * 15).collect();
        let source = image(4, &rows);
        let Bitmap::Image {
            pixels: exact,
            alpha,
        } = &source
        else {
            unreachable!();
        };
        // REMALLOC keeps the larger buffer.
        let mut kept = exact.as_raw().clone();
        kept.resize(kept.len() * 2, 200);
        let kept = Bitmap::Image {
            pixels: Arc::new(Pixels::from_raw(4, 4, kept).unwrap()),
            alpha: *alpha,
        };
        let axes = ResizeAxes {
            x: [0, 399, 700],
            y: [0, 399, 700],
        };
        for version in [481, 500, 555] {
            let [exact, kept] = [&source, &kept].map(|source| {
                source
                    .resampled(axes, ResizeFilter::Size3, version)
                    .unwrap()
            });
            assert_eq!(pixels(&exact), pixels(&kept), "{version}");
        }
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
        box_reduce(&rows, &mut output, axes, true, false).unwrap();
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

    #[test]
    fn four_leaf_uses_two_distinct_resize_option_two_workers() {
        let source = image(
            4,
            &[
                2, 8, 10, 20, 21, 32, 45, 68, 50, 60, 100, 160, 84, 96, 110, 170,
            ],
        );
        let axes = ResizeAxes {
            x: [0, 300, 200],
            y: [0, 300, 200],
        };
        let linear = source.resampled(axes, ResizeFilter::Size2Alt, 247).unwrap();
        // The row at Y=1 uses the integer part of native 1.5, hence logical
        // row 2. Only X blends, halfway between 60 and 100.
        assert_eq!(linear.pixel((1, 0)), Some([80, 3, 20, 255]));
        let pair = source.resampled(axes, ResizeFilter::Size3Alt, 247).unwrap();
        // Native step=2 picks opposite corners across adjacent rows.
        assert_eq!(pair.pixel((0, 0)), Some([14, 3, 20, 255]));
        assert_eq!(pair.pixel((0, 1)), Some([72, 3, 20, 255]));
    }

    #[test]
    fn four_leaf_box_filter_samples_the_dib_padding() {
        let source = image(3, &[130, 60, 90, 130, 60, 90, 130, 60, 90]);
        let axes = ResizeAxes {
            x: [100, 200, 100],
            y: [0, 200, 100],
        };
        // Each 12-byte row contains three BGR pixels and three pad bytes.
        // The native three-wide box starts at X=1, so each row contributes
        // red 60, 90 and 0.
        let output = source.resampled(axes, ResizeFilter::Size3, 247).unwrap();
        assert_eq!(output.pixel((0, 0)), Some([50, 2, 13, 255]));
    }

    #[test]
    fn eroge_size5_clears_only_margins_on_reused_pixels() {
        let source = image(4, &[2; 16]);
        let retained = image(
            4,
            &[
                31, 41, 59, 26, 53, 58, 97, 93, 23, 84, 62, 64, 33, 83, 27, 95,
            ],
        );
        let axes = ResizeAxes {
            x: [-100, 200, 400],
            y: [0, 300, 400],
        };
        let output = source
            .resampled_with_backing(axes, ResizeFilter::Size5, 290, Some(&retained))
            .unwrap();
        assert_eq!(output.pixel((0, 1)), Some([0; 4]));
        assert_eq!(output.pixel((1, 1)), Some([58, 3, 20, 255]));
        assert_eq!(output.pixel((3, 1)), Some([93, 3, 20, 255]));
        let output = source
            .resampled_with_backing(axes, ResizeFilter::Unwritten, 290, Some(&retained))
            .unwrap();
        assert_eq!(pixels(&output), pixels(&retained));
    }

    #[test]
    fn rotation_mode_two_keeps_raw_bytes_outside_the_written_span() {
        let source = image(7, &(1..=42).collect::<Vec<_>>());
        let retained = Bitmap::solid(6, 7, [211, 71, 101, 81]).unwrap();
        let output = source
            .rotated_with_backing(2, 37, 481, Some(&retained))
            .unwrap();
        assert_eq!(output.size(), (6, 7));
        // Source stride is 7. Native output position (3,2) is linear
        // index 17, read back at (5,2) through the retained stride of 6.
        assert_eq!(output.pixel((5, 2)), Some([18, 3, 20, 255]));
        assert_eq!(output.pixel((1, 3)), Some([211, 71, 101, 81]));
        let quarter = image(3, &(1..=12).collect::<Vec<_>>())
            .rotated_with_backing(2, 90, 481, Some(&Bitmap::solid(3, 4, [97; 4]).unwrap()))
            .unwrap();
        // With sx=3, mode 2 addresses the next native row. The suffix
        // outside its quarter-turn span is explicitly cleared.
        assert_eq!(quarter.pixel((0, 0)), Some([7, 3, 20, 255]));
        assert_eq!(quarter.pixel((1, 0)), Some([10, 3, 20, 255]));
        assert_eq!(quarter.pixel((2, 0)), Some([0; 4]));
    }

    #[test]
    fn narrow_rotation_clears_before_sampling_the_next_row() {
        let source = Bitmap::solid(2, 9, [37, 93, 171, 255]).unwrap();
        let target = Bitmap::solid(2, 9, [18, 49, 120, 97]).unwrap();
        let result = source
            .rotated_with_backing(1, 116, 481, Some(&target))
            .unwrap();
        // Erewhon 0x43a221/0x43a2d8 use a running destination pointer.
        // When the span is empty its suffix can reach the following row.
        assert_eq!(result.pixel((0, 7)), Some([0; 4]));
    }

    #[test]
    fn rotation_linear_quarter_turn_reads_the_extra_source_row() {
        let source = Bitmap::solid(100, 12, [37, 93, 171, 255]).unwrap();
        let target = Bitmap::solid(100, 12, [18, 49, 120, 97]).unwrap();
        let result = source
            .rotated_with_backing(2, 270, 481, Some(&target))
            .unwrap();
        // Erewhon 0x439a49 reads source (44, 12) by linear address.
        assert_eq!(result.pixel((44, 0)), Some([0; 4]));
        assert_eq!(result.pixel((45, 0)), Some([37, 93, 171, 255]));
    }

    #[test]
    fn four_leaf_rotation_uses_padded_source_and_retained_target_strides() {
        let source = image(4, &(1..=12).collect::<Vec<_>>());
        let target = Bitmap::solid(3, 4, [73, 19, 200, 255]).unwrap();
        let output = source
            .rotated_with_backing(2, 0, 247, Some(&target))
            .unwrap();
        // Both row pitches are 12 bytes. The worker copies three source
        // rows, so the top row of the four-row bottom-up target is untouched.
        assert_eq!(output.size(), (3, 4));
        assert_eq!(output.pixel((0, 0)), Some([73, 19, 200, 255]));
        assert_eq!(output.pixel((0, 1)), Some([1, 3, 20, 255]));
        assert_eq!(output.pixel((2, 3)), Some([11, 3, 20, 255]));
        let source = image(3, &(1..=12).collect::<Vec<_>>());
        let output = source.rotated(2, 90, 247).unwrap();
        // Native X=3 is outside the visible source and leaves the blank intact.
        assert_eq!(output.pixel((0, 3)), Some([0, 0, 0, 255]));
    }

    #[test]
    fn four_leaf_rotation_clears_inverse_alpha_bytes_to_zero() {
        let source = Bitmap::solid(5, 5, [87, 49, 193, 61]).unwrap();
        let quarter = source.rotated(1, 90, 247).unwrap();
        assert_eq!(quarter.pixel((2, 2)), Some([87, 49, 193, 61]));
        assert_eq!(quarter.pixel((4, 2)), Some([0, 0, 0, 255]));
        assert!(quarter.has_alpha());

        let unmarked =
            Bitmap::with_native_alpha(Pixels::from_pixel(1, 1, Pixel([87, 49, 193, 61])), false);
        let identity = unmarked.rotated(1, 0, 247).unwrap();
        assert_eq!(identity.pixel((0, 0)), Some([87, 49, 193, 255]));
        assert!(!identity.has_alpha());
    }

    #[test]
    fn four_leaf_linear_quarter_turn_keeps_pixels_with_an_invalid_source_coordinate() {
        let source = Bitmap::solid(9, 10, [87, 49, 193, 61]).unwrap();
        let target = Bitmap::solid(9, 10, [39, 151, 97, 23]).unwrap();
        let result = source
            .rotated_with_backing(2, 270, 247, Some(&target))
            .unwrap();
        // The first sample has X=-1, even though its byte offset is in range.
        assert_eq!(result.pixel((0, 9)), Some([39, 151, 97, 23]));
        assert_eq!(result.pixel((0, 8)), Some([87, 49, 193, 61]));
    }

    #[test]
    fn four_leaf_retained_rotation_keeps_bytes_in_the_destination_stride() {
        let source = Bitmap::solid(5, 1, [15, 72, 143, 91]).unwrap();
        let target = Bitmap::from(Pixels::from_fn(1, 5, |_, y| {
            Pixel([y as u8, 72 + y as u8, 142, 22 + y as u8])
        }));
        // At a negative angle the native worker writes no bytes. The
        // destination's unaligned Alpha bytes keep their positions too.
        let result = source
            .rotated_with_backing(2, -94, 247, Some(&target))
            .unwrap();
        assert_eq!(pixels(&result), pixels(&target));
    }

    #[test]
    fn drapri_rotation_two_uses_independent_trig_steps_for_bilinear_neighbours() {
        let source = Bitmap::from(Pixels::from_fn(7, 6, |x, y| {
            Pixel([
                (20 * x + 9 * y) as u8,
                (7 * x + 21 * y) as u8,
                (11 * x + 5 * y) as u8,
                (20 + 5 * x + 19 * y) as u8,
            ])
        }));
        let output = source.rotated_bilinear(37, 555, None).unwrap();
        // Native q at (4,2) is (288387,183709). The second taps lie
        // at x=5 and y=3. Fractions are 102 and 205 out of 256.
        assert_eq!(output.pixel((4, 2)), Some([112, 88, 62, 94]));
        // At (5,2) the X step still points to x=5 and the Y step reaches y=4.
        assert_eq!(output.pixel((5, 2)), Some([130, 106, 72, 109]));
    }

    #[test]
    fn erewhon_size4_averages_vertically_before_horizontally() {
        let source = image(4, &[11, 11, 0, 0, 12, 18, 0, 0]);
        let axes = ResizeAxes {
            x: [0, 300, 200],
            y: [0, 100, 100],
        };
        // The first quad reads integer coordinates (0,0),(1,0),(0,1),(1,1).
        // PAVGB rounds the columns to 12 and 15, then rounds 27/2 to 14.
        let output = source.resampled(axes, ResizeFilter::Size4(1), 481).unwrap();
        assert_eq!(output.pixel((0, 0)), Some([14, 3, 20, 255]));
    }

    #[test]
    fn cubic_resize_uses_290_bottom_up_rows_and_keeps_the_alpha_flag() {
        let source = Bitmap::with_native_alpha(
            Pixels::from_fn(4, 4, |_, y| Pixel([(17 * y) as u8, 23, 101, 80])),
            false,
        );
        let axes = ResizeAxes {
            x: [0, 300, 100],
            y: [0, 300, 100],
        };
        let early = source.resampled(axes, ResizeFilter::Size3, 290).unwrap();
        let later = source.resampled(axes, ResizeFilter::Size3, 481).unwrap();
        // Integer origin in the native row order is the only nonzero tap.
        assert_eq!(early.pixel((0, 0)), Some([51, 23, 101, 80]));
        assert_eq!(later.pixel((0, 0)), Some([0, 23, 101, 80]));
        assert!(!early.has_alpha());
    }

    #[test]
    fn cubic_keeps_a_negative_nonzero_weight_sum() {
        let source = image(4, &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0]);
        let result = source
            .resampled(
                ResizeAxes {
                    x: [300, 1500, 1600],
                    y: [300, 900, 1600],
                },
                ResizeFilter::Size3,
                481,
            )
            .unwrap();
        // In-bound taps at (1,1) have weights -7,-32,4,-4,38. The only
        // nonzero red sample is 5 at weight -7, so (-35)/(-1) gives 35.
        assert_eq!(result.pixel((1, 1)).unwrap()[0], 35);
    }

    #[test]
    fn integer_filter_clips_from_the_last_negative_to_the_first_high_index() {
        assert_eq!(visible_span(5, 3, |i| 2 - i), 5..5);
        assert_eq!(visible_span(5, 3, |i| 4 - i), 0..0);
        let source = image(2, &[1, 2, 3, 4]);
        let error = source
            .resampled(
                ResizeAxes {
                    x: [0, 100, 300],
                    y: [0, 100, 300],
                },
                ResizeFilter::Size4(4),
                290,
            )
            .err()
            .unwrap();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    fn drapri_size4_drops_the_start_fraction_and_uses_a_one_pixel_divisor() {
        let cropped = FixedGrid::new([325, 725, 500], false);
        let single = FixedGrid::new([0, 150, 100], false);
        assert_eq!((cropped.base, cropped.q(0, 2, 500)), (3, 0));
        assert_eq!(single.q(1, 2, 100), 192);
    }

    #[test]
    fn old_size4_early_return_preserves_a_named_buffer_for_either_enlarged_axis() {
        let source = image(4, &(1..=16).collect::<Vec<_>>());
        let crop_and_enlarge = [0, 100, 300];
        let reduce = [0, 300, 200];
        for axes in [
            ResizeAxes {
                x: crop_and_enlarge,
                y: reduce,
            },
            ResizeAxes {
                x: reduce,
                y: crop_and_enlarge,
            },
        ] {
            let retained = Bitmap::solid(
                (axes.x[2] / 100).into(),
                (axes.y[2] / 100).into(),
                [173, 99, 61, 46],
            )
            .unwrap();
            let output = source
                .resampled_with_backing(axes, ResizeFilter::Size4(3), 500, Some(&retained))
                .unwrap();
            assert_eq!(pixels(&output), pixels(&retained));
        }
    }

    #[test]
    fn euphoria_size4_clears_margins_and_keeps_unwritten_interior_pixels() {
        let source = image(6, &(1..=36).collect::<Vec<_>>());
        let axes = ResizeAxes {
            x: [-100, 400, 300],
            y: [0, 500, 300],
        };
        let sentinel = [137, 19, 211, 59];
        let retained = Bitmap::solid(3, 3, sentinel).unwrap();
        let mode1 = source
            .resampled_with_backing(axes, ResizeFilter::Size4(1), 500, Some(&retained))
            .unwrap();
        // Native X span is 1..3. Only row zero runs the mode-1 main loop.
        assert_eq!(mode1.pixel((0, 0)), Some([0; 4]));
        assert_eq!(mode1.pixel((2, 0)), Some(sentinel));
        assert_eq!(mode1.pixel((0, 1)), Some(sentinel));
        let mode3 = source
            .resampled_with_backing(axes, ResizeFilter::Size4(3), 500, Some(&retained))
            .unwrap();
        assert_eq!(mode3.pixel((0, 2)), Some([0; 4]));
    }

    #[test]
    fn euphoria_size4_uses_four_rows_and_a_relative_byte_offset_for_the_tail() {
        let four_rows = Bitmap::from(Pixels::from_fn(4, 8, |_, y| {
            Pixel([[2, 9, 50, 201, 25, 70, 78, 142][y as usize], 3, 20, 255])
        }));
        let output = four_rows
            .resampled(
                ResizeAxes {
                    x: [0, 300, 200],
                    y: [0, 700, 200],
                },
                ResizeFilter::Size4(2),
                500,
            )
            .unwrap();
        // Two samples in each of four rows. In each row the red values agree.
        assert_eq!(output.pixel((0, 0)), Some([65, 3, 20, 255]));
        let source = Bitmap::from(Pixels::from_fn(4, 5, |x, y| {
            Pixel([
                if y == 1 {
                    [50, 80, 111, 142][x as usize]
                } else {
                    100
                },
                3,
                20,
                255,
            ])
        }));
        let output = source
            .resampled(
                ResizeAxes {
                    x: [0, 300, 200],
                    y: [100, 400, 200],
                },
                ResizeFilter::Size4(3),
                500,
            )
            .unwrap();
        // The last output row reads two bytes into source row 1's samples.
        assert_eq!(output.pixel((0, 1)), Some([20, 255, 65, 3]));
    }

    #[test]
    fn lanczos_single_source_pixel_and_first_pass_alpha_snap() {
        let one = Bitmap::solid(1, 1, [101, 7, 177, 255]).unwrap();
        let enlarged = one
            .resampled(
                ResizeAxes {
                    x: [0, 0, 300],
                    y: [0, 0, 300],
                },
                ResizeFilter::Size5,
                481,
            )
            .unwrap();
        // Each pass uses weight 3*65536 and normalizes by one more.
        assert_eq!(enlarged.pixel((0, 0)).unwrap()[0], 99);
        let source = Bitmap::solid(2, 2, [101, 7, 177, 254]).unwrap();
        let drapri = source
            .resampled(
                ResizeAxes {
                    x: [0, 100, 200],
                    y: [0, 100, 200],
                },
                ResizeFilter::Size5,
                555,
            )
            .unwrap();
        // The first pass takes A=254 to 253, which snaps back to 255.
        assert_eq!(drapri.pixel((0, 0)).unwrap()[3], 255);
        assert_eq!(weighted(&[(0, -1)], |_| [91; 4], false), [0; 4]);
    }

    #[test]
    fn rotation_uses_signed_degrees_and_only_marks_alpha_on_non_half_turns() {
        let source = image(7, &(1..=42).collect::<Vec<_>>());
        let wrapped = source.rotated(1, (1i64 << 32) + 90, 481).unwrap();
        assert_eq!(
            pixels(&wrapped),
            pixels(&source.rotated(1, 90, 481).unwrap())
        );
        let quarter = source.rotated(1, 90, 247).unwrap();
        assert_eq!(quarter.pixel((6, 0)), Some([0, 0, 0, 255]));
        assert!(!quarter.has_alpha());
        assert!(!source.rotated(1, 180, 481).unwrap().has_alpha());
        assert!(source.rotated(1, 90, 481).unwrap().has_alpha());
        assert_eq!(
            source.rotated(3, 37, 481).err().unwrap().kind(),
            io::ErrorKind::Unsupported
        );
        let kept = Bitmap::solid(7, 6, [7, 90, 53, 41]).unwrap();
        let negative = source
            .rotated_with_backing(1, -37, 481, Some(&kept))
            .unwrap();
        assert_eq!(pixels(&negative), pixels(&kept));
    }

    #[test]
    fn rotation_changes_corner_pairs_and_truncates_mode_two_linear_coordinates() {
        let source = image(7, &(1..=42).collect::<Vec<_>>());
        // Both samples lie inside native span X=3..5 at Y=1. The inverse
        // coordinates are (4,4) at 143 degrees and (1,4) at 217 degrees.
        assert_eq!(
            source.rotated(1, 143, 481).unwrap().pixel((3, 1)).unwrap()[0],
            33
        );
        assert_eq!(
            source.rotated(1, 217, 481).unwrap().pixel((3, 1)).unwrap()[0],
            30
        );
        let landscape = image(6, &(1..=18).collect::<Vec<_>>());
        // The 270-degree span is [2,4). Its exclusive right endpoint would
        // read source (2,0).
        assert_eq!(
            landscape.rotated(1, 270, 481).unwrap().pixel((4, 0)),
            Some([0; 4])
        );
        let portrait = image(3, &(1..=15).collect::<Vec<_>>());
        // 73 degrees gives X=-59808 and Y=169392 in 16.16. The worker reads
        // the first column at row 2. A floor would read the preceding row.
        assert_eq!(
            portrait.rotated(2, 73, 481).unwrap().pixel((1, 4)).unwrap()[0],
            7
        );
    }
}
