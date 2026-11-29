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
        let width = i64::from(axes.x[2] / 100);
        let height = i64::from(axes.y[2] / 100);
        dimensions(width, height)?;
        let (w, h) = self.size();
        let columns = samples(axes.x, w, true);
        let rows = samples(axes.y, h, false);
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
            alpha: self.has_alpha(),
        })
    }
}

fn samples(axis: [i32; 3], source: i64, horizontal: bool) -> Vec<(u32, usize, u32)> {
    let [start, end, length] = axis.map(i64::from);
    let extent = end - start;
    let base = start / 100;
    let fraction = (start % 100) * 256 / 100;
    let divisor = if length == 100 { 100 } else { length - 100 };
    let (before, after) = if length < extent {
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
        let weight = if horizontal {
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
