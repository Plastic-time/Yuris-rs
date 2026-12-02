use std::io;

use crate::{Bitmap, Pixel, Rect, surface};

#[derive(Clone, Copy)]
pub enum Blur5 {
    Box([u8; 3]),
    Weighted,
}

impl Bitmap {
    /// Replaces the source rectangle with a separate, alpha-marked bitmap.
    pub fn blur5(&self, area: Rect, radius: u32, kernel: Blur5) -> io::Result<Bitmap> {
        let (width, height) = self.size();
        let source_stride = width as usize;
        let area = area.intersect(Rect::new(0, 0, width, height));
        let width = area.right.saturating_sub(area.left).max(0) as usize;
        let height = area.bottom.saturating_sub(area.top).max(0) as usize;
        let radius = match radius {
            0 => 1,
            1..=256 => radius as usize,
            _ => return Err(invalid("CGACT BLUR5 SET must be in 0..=256")),
        };
        let (rgb, weights) = match kernel {
            Blur5::Box(rgb) => (rgb, None),
            Blur5::Weighted => {
                // The original's generated table has room for 256 weights.
                if radius >= 128 {
                    return Err(invalid("CGACT BLUR5 radius exceeds its weight table"));
                }
                let weights: Vec<u32> = (0..=2 * radius)
                    .map(|index| 512 >> index.abs_diff(radius).saturating_sub(radius / 4).min(10))
                    .collect();
                if [width, height]
                    .into_iter()
                    .any(|n| n > 0 && weights[..=radius.min(n - 1)].iter().all(|&w| w == 0))
                {
                    return Err(invalid("CGACT BLUR5 window has no positive weights"));
                }
                ([0; 3], Some(weights))
            }
        };

        let mut out = surface(width as i64, height as i64, [0; 4])?;
        if width == 0 || height == 0 {
            return Ok(out.into());
        }
        let mut horizontal = Vec::new();
        horizontal
            .try_reserve_exact(width * height)
            .map_err(io::Error::other)?;
        for y in 0..height {
            line(
                width,
                radius,
                weights.as_deref(),
                |x| {
                    self.pixel((area.left + x as i64, area.top + y as i64))
                        .unwrap()[3]
                },
                |_, alpha| horizontal.push(alpha),
            );
        }
        let [r, g, b] = rgb;
        for x in 0..width {
            line(
                height,
                radius,
                weights.as_deref(),
                |y| horizontal[y * width + x],
                |y, alpha| {
                    // Both passes retain the source coordinates and row stride.
                    let index = (area.top as usize + y) * source_stride + area.left as usize + x;
                    if index < width * height {
                        out.put_pixel(
                            (index % width) as u32,
                            (index / width) as u32,
                            Pixel([r, g, b, alpha]),
                        );
                    }
                },
            );
        }
        let mut bitmap = Bitmap::from(out);
        bitmap.mark_alpha();
        Ok(bitmap)
    }
}

fn line(
    length: usize,
    radius: usize,
    weights: Option<&[u32]>,
    read: impl Fn(usize) -> u8,
    mut write: impl FnMut(usize, u8),
) {
    if let Some(weights) = weights {
        for i in 0..length {
            let left = i.saturating_sub(radius);
            let right = (i + radius + 1).min(length);
            let weights = &weights[..right - left];
            // The first surviving source pixel always takes weight zero's index.
            let sum: u32 = (left..right)
                .zip(weights)
                .map(|(j, w)| u32::from(read(j)) * w)
                .sum();
            write(i, (sum / weights.iter().sum::<u32>()) as u8);
        }
    } else {
        let mut left = 0;
        let mut right = (radius + 1).min(length);
        let mut sum: u32 = (left..right).map(|j| u32::from(read(j))).sum();
        for i in 0..length {
            write(i, (sum / (right - left) as u32) as u8);
            if i >= radius {
                sum -= u32::from(read(left));
                left += 1;
            }
            if right < length {
                sum += u32::from(read(right));
                right += 1;
            }
        }
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cropped_blur5_keeps_source_coordinates_and_stride() {
        let input = Bitmap::from(crate::Pixels::from_fn(4, 3, |x, y| {
            Pixel([71, 52, 33, (7 + 21 * (4 * y + x)) as u8])
        }));
        for (kernel, rgb, alpha) in [
            (Blur5::Box([17, 35, 63]), [17, 35, 63], 80),
            (Blur5::Box([0; 3]), [0; 3], 80),
            (Blur5::Weighted, [0; 3], 98),
        ] {
            let output = input.blur5(Rect::new(1, 0, 2, 2), 1, kernel).unwrap();
            assert_eq!(output.size(), (2, 2));
            assert!(output.has_alpha());
            let [r, g, b] = rgb;
            assert_eq!(output.pixel((0, 0)), Some([0; 4]));
            assert_eq!(output.pixel((1, 0)), Some([r, g, b, alpha]));
            assert_eq!(output.pixel((0, 1)), Some([r, g, b, alpha]));
            assert_eq!(output.pixel((1, 1)), Some([0; 4]));

            let below_prefix = input.blur5(Rect::new(1, 1, 2, 2), 1, kernel).unwrap();
            for y in 0..2 {
                for x in 0..2 {
                    assert_eq!(below_prefix.pixel((x, y)), Some([0; 4]));
                }
            }
        }
    }

    #[test]
    fn blur5_restarts_its_weight_table_on_a_clipped_edge() {
        let mut image = surface(5, 5, [71, 52, 33, 0]).unwrap();
        image.put_pixel(2, 2, Pixel([4, 13, 37, 255]));
        let source = Bitmap::from(image);
        let area = Rect::new(0, 0, 5, 5);
        let weighted = source.blur5(area, 1, Blur5::Weighted).unwrap();
        assert_eq!(weighted.pixel((2, 2)), Some([0, 0, 0, 63]));
        let boxed = source.blur5(area, 0, Blur5::Box([17, 35, 63])).unwrap();
        assert_eq!(boxed.pixel((2, 2)), Some([17, 35, 63, 28]));
        assert_eq!(boxed.pixel((0, 0)), Some([17, 35, 63, 0]));

        let mut pair = surface(2, 1, [71, 52, 33, 0]).unwrap();
        pair.put_pixel(1, 0, Pixel([1, 2, 3, 255]));
        let area = Rect::new(0, 0, 2, 1);
        let forward = Bitmap::from(pair.clone())
            .blur5(area, 1, Blur5::Weighted)
            .unwrap();
        assert_eq!(forward.pixel((0, 0)), Some([0, 0, 0, 170]));
        pair.get_pixel_mut(0, 0)[3] = 255;
        pair.get_pixel_mut(1, 0)[3] = 0;
        let backward = Bitmap::from(pair).blur5(area, 1, Blur5::Weighted).unwrap();
        assert_eq!(backward.pixel((0, 0)), Some([0, 0, 0, 85]));
        assert!(
            source
                .blur5(Rect::new(0, 0, 1, 1), 13, Blur5::Weighted)
                .is_err()
        );
        // This rectangle still contains positive weights at radius 128.
        // The table-length check is the only reason to reject it.
        let large = Bitmap::solid(129, 131, [27, 31, 71, 113]).unwrap();
        let large_area = Rect::new(0, 0, 129, 131);
        assert!(large.blur5(large_area, 128, Blur5::Weighted).is_err());
        assert!(source.blur5(area, 257, Blur5::Box([0; 3])).is_err());
    }
}
