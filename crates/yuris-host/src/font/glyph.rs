use std::io;

use super::{FontCharset, TextStyle};
use crate::{Pixel, Pixels, Rect};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextVersion {
    V247,
    V290,
    V481,
    V500,
    V555Nine,
    V555Cross,
}

impl TextVersion {
    pub fn charset(self) -> FontCharset {
        match self {
            Self::V247 | Self::V290 | Self::V500 => FontCharset::ShiftJis,
            _ => FontCharset::Default,
        }
    }

    pub fn raster_height(self, width: i64, antialias: bool) -> i64 {
        let scale = if self.early() || antialias { 4 } else { 1 };
        width.saturating_mul(scale)
    }

    #[cfg(any(windows, test))]
    pub(super) fn measure_size(self, style: &TextStyle) -> (i64, i64) {
        let height = if matches!(self, Self::V290 | Self::V500) {
            style.width
        } else {
            style.height
        };
        (style.width, height)
    }

    fn early(self) -> bool {
        matches!(self, Self::V247 | Self::V290)
    }

    fn modern(self) -> bool {
        matches!(self, Self::V481 | Self::V555Nine | Self::V555Cross)
    }

    fn offsets(self, set: i32) -> (&'static [(i64, i64)], i64) {
        const ORIGIN: &[(i64, i64)] = &[(0, 0)];
        const SHADOW: &[(i64, i64)] = &[(1, 0), (0, 1), (1, 1)];
        const CROSS: &[(i64, i64)] = &[(1, 0), (0, -1), (0, 0), (0, 1), (-1, 0)];
        const SQUARE: &[(i64, i64)] = &[
            (1, -1),
            (1, 0),
            (1, 1),
            (0, -1),
            (0, 0),
            (0, 1),
            (-1, -1),
            (-1, 0),
            (-1, 1),
        ];
        match (self, set) {
            (Self::V247, _) | (_, 0) => (ORIGIN, 0),
            (_, 11..) if self.modern() => (SHADOW, i64::from(set - 10)),
            (Self::V555Cross, _) => (CROSS, i64::from(set)),
            _ => (SQUARE, i64::from(set)),
        }
    }
}

/// The raster is a 1-bpp DIB with white bits set and the top row first.
pub(super) struct MonoGlyph {
    pub(super) side: usize,
    pub(super) bits: Vec<u8>,
    /// The last ink column, counted from zero.
    right: usize,
    /// The first ink row and the row after the last one.
    rows: (usize, usize),
}

impl MonoGlyph {
    pub(super) fn from_bits(side: usize, bits: Vec<u8>) -> Self {
        let mut right = 0;
        let mut rows = None;
        for (y, row) in bits.chunks_exact(side / 8).enumerate() {
            if let Some(x) = row.iter().rposition(|&byte| byte != 255) {
                right = right.max(8 * x + 7 - row[x].trailing_ones() as usize);
                rows.get_or_insert((y, 0)).1 = y + 1;
            }
        }
        Self {
            side,
            bits,
            right,
            rows: rows.unwrap_or((side, 0)),
        }
    }

    pub(super) fn blank() -> Self {
        Self::from_bits(8, vec![255; 8])
    }

    fn byte(&self, row: usize, col: usize) -> u8 {
        let stride = self.side / 8;
        if row < self.side && col < stride {
            self.bits[row * stride + col]
        } else {
            255
        }
    }

    fn nibble(&self, row: usize, col: usize) -> u8 {
        let byte = self.byte(row, col / 2);
        (if col.is_multiple_of(2) {
            byte >> 4
        } else {
            byte
        }) & 15
    }

    pub(super) fn measure(
        &self,
        version: TextVersion,
        size: (i64, i64),
        bytes: usize,
        pitch: i8,
    ) -> (i64, i64) {
        let (w, h) = size;
        let bottom = if version.early() {
            self.rows.1
        } else {
            self.side - self.rows.0
        };
        match pitch {
            0 => (w / (3 - bytes as i64), h),
            1 => (
                w.min((self.right / 4 + 4) as i64),
                h.min((bottom / 4 + 4) as i64),
            ),
            _ => (w.min(4), h.min(4)),
        }
    }
}

/// The first character of a text without its terminator, and its byte count.
/// A lead byte takes two bytes even when the text ends after it.
pub(super) fn next_char(text: &[u8]) -> Option<([u8; 2], usize)> {
    let (&first, rest) = text.split_first()?;
    Some(match first {
        0x81..=0x9f | 0xe0..=0xfc => ([first, rest.first().copied().unwrap_or(0)], 2),
        _ => ([first, 0], 1),
    })
}

pub struct GlyphPaint<'a> {
    pub style: &'a TextStyle,
    pub version: TextVersion,
    pub set: i32,
    /// Width mode from the enumerated font record.
    pub pitch: i8,
}

impl GlyphPaint<'_> {
    pub(super) fn check_size(&self) -> io::Result<()> {
        let (w, h) = (self.style.width, self.style.height);
        if !(1..=256).contains(&w) || !(1..=256).contains(&h) {
            return Err(invalid("font size outside 1–256 pixels"));
        }
        if h * 100 < w && !self.version.early() {
            return Err(invalid("font size has a zero integer aspect ratio"));
        }
        Ok(())
    }

    pub(super) fn stamp(&self, pixels: &mut Pixels, mask: &MonoGlyph, pen: (i64, i64)) -> bool {
        let Self {
            style,
            version,
            set,
            ..
        } = *self;
        let (w, h) = (style.width, style.height);
        let (pattern, radius) = version.offsets(set);
        let rotation = if version.modern() { style.rotation } else { 0 };
        let (overdraw_width, sample_limit) = match version {
            TextVersion::V247 | TextVersion::V290 if !style.antialias => (w & !1, mask.side),
            TextVersion::V247 | TextVersion::V290 => {
                let limit = if version == TextVersion::V290 && style.compose {
                    (4 * w) as usize
                } else {
                    mask.side
                };
                ((w + 1) & !1, limit)
            }
            TextVersion::V500 if style.antialias => ((w + 1) & !1, (4 * h) as usize),
            TextVersion::V500 => (w, h as usize),
            _ => (w, mask.side),
        };

        let bounds = Rect::image(pixels);
        let origins = pattern
            .iter()
            .map(|&(x, y)| {
                (
                    pen.0.saturating_add(radius * x),
                    pen.1.saturating_add(radius * y),
                )
            })
            .filter(|&(x, y)| x >= 0 && y >= 0 && x <= bounds.right - w && y <= bounds.bottom - h);
        let mut origins = origins.peekable();
        if origins.peek().is_none() {
            return false;
        }
        let corners = colors(style, version, rotation);
        let ratio = (100 * h / w).max(1);
        // Reuse the same raster and color interpolation for each shifted impression.
        let mut ink = Vec::with_capacity((overdraw_width * h) as usize);
        for y in 0..h {
            let row = match version {
                TextVersion::V247 | TextVersion::V290 if !style.antialias => 4 * y + 3,
                TextVersion::V247 => 4 * y,
                TextVersion::V290 if !style.compose => 4 * y,
                _ if style.antialias => 400 * y / ratio,
                _ => 100 * y / ratio,
            } as usize;
            if row >= sample_limit || row >= mask.side {
                break;
            }
            let [left, right] = [
                lerp(corners[0], corners[2], y, h - 1),
                lerp(corners[1], corners[3], y, h - 1),
            ];
            for x in 0..overdraw_width {
                let x = x as usize;
                let color = lerp(left, right, x as i64, w - 1);
                let alpha = if style.antialias {
                    let dark: u32 = (row..row + 4)
                        .map(|y| 4 - mask.nibble(y, x).count_ones())
                        .sum();
                    (dark * if version.modern() { 18 } else { 16 }).min(255) as u8
                } else if version.early() {
                    if 15 - mask.nibble(row, x) >= 10 {
                        255
                    } else {
                        0
                    }
                } else if mask.byte(row, x / 8) & (128 >> (x % 8)) == 0 {
                    255
                } else {
                    0
                };
                ink.push((color, alpha));
            }
        }
        for (left, top) in origins {
            for (i, &(color, alpha)) in ink.iter().enumerate() {
                let u = i as i64 % overdraw_width;
                let v = i as i64 / overdraw_width;
                let (x, y) = match rotation {
                    1 => (h - 1 - v, u),
                    2 => (w - 1 - u, h - 1 - v),
                    3 => (v, w - 1 - u),
                    _ => (u, v),
                };
                let (x, y) = (left + x, top + y);
                if version == TextVersion::V247 && !(0..bounds.right).contains(&x) {
                    apply_dib_overflow(pixels, (x, y), color, alpha, style);
                    continue;
                }
                let (x, y) = if version != TextVersion::V247 && !(0..bounds.right).contains(&x) {
                    let rows = x.div_euclid(bounds.right);
                    let y = if version == TextVersion::V290 {
                        y - rows
                    } else {
                        y + rows
                    };
                    (x.rem_euclid(bounds.right), y)
                } else {
                    (x, y)
                };
                // A paired write on an odd width, or a rotated rectangle,
                // can cross a physical row inside the native backing buffer.
                if (0..bounds.right).contains(&x) && (0..bounds.bottom).contains(&y) {
                    apply(
                        pixels.get_pixel_mut(x as u32, y as u32),
                        color,
                        alpha,
                        style,
                        version,
                    );
                }
            }
        }
        true
    }
}

fn apply_dib_overflow(
    pixels: &mut Pixels,
    (x, y): (i64, i64),
    color: [u8; 3],
    coverage: u8,
    style: &TextStyle,
) {
    let (width, height) = (i64::from(pixels.width()), i64::from(pixels.height()));
    let stride = (3 * width + 3) & !3;
    let start = (height - 1 - y) * stride + 3 * x;
    // RGB and inverse alpha each use three BGR bytes, including DIB padding.
    let writes: [_; 3] = std::array::from_fn(|channel| {
        let offset = start + channel as i64;
        let row = offset.div_euclid(stride);
        let byte = offset.rem_euclid(stride);
        if !(0..height).contains(&row) || byte >= 3 * width {
            return None;
        }
        let (x, y) = ((byte / 3) as u32, (height - 1 - row) as u32);
        Some((x, y, (2 - byte % 3) as usize, *pixels.get_pixel(x, y)))
    });
    for (source_channel, write) in writes.into_iter().enumerate() {
        let Some((x, y, channel, mut sample)) = write else {
            continue;
        };
        let mut mapped = color;
        mapped[channel] = color[2 - source_channel];
        apply(&mut sample, mapped, coverage, style, TextVersion::V247);
        let dest = pixels.get_pixel_mut(x, y);
        dest[channel] = sample[channel];
        // The visible alpha is the B byte of the separate inverse plane.
        if channel == 2 {
            dest[3] = sample[3];
        }
    }
}

fn apply(
    dest: &mut Pixel<u8>,
    color: [u8; 3],
    coverage: u8,
    style: &TextStyle,
    version: TextVersion,
) {
    let [r, g, b] = color;
    if !style.antialias && !version.early() {
        if coverage == 255 {
            *dest = Pixel([r, g, b, 255]);
        } else if !style.compose {
            *dest = Pixel([0, 0, 0, 255]);
        }
        return;
    }
    if !style.compose {
        *dest = Pixel([r, g, b, coverage]);
        return;
    }
    let a = i32::from(coverage);
    let old_alpha = i32::from(dest[3]);
    let (alpha, weight) = if version == TextVersion::V247 {
        (255 - (((255 - old_alpha) * (256 - a)) >> 8), a)
    } else {
        (old_alpha + a - ((old_alpha * (a + 1)) >> 8), a + 1)
    };
    for i in 0..3 {
        let old = i32::from(dest[i]);
        dest[i] = (old + (i32::from(color[i]) - old) * weight / (alpha + 1)) as u8;
    }
    dest[3] = alpha as u8;
}

fn colors(style: &TextStyle, version: TextVersion, rotation: u8) -> [[u8; 3]; 4] {
    let p = style.color;
    let q = style.color2.unwrap_or(p);
    let m = lerp(p, q, 1, 2);
    let gradient = match version {
        TextVersion::V247 => 0,
        TextVersion::V290 if style.antialias && style.compose => 1,
        TextVersion::V290 => 0,
        TextVersion::V500 => 1,
        _ => style.gradient,
    };
    const DIRECTIONS: [[u8; 9]; 4] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8],
        [0, 3, 4, 2, 1, 8, 5, 6, 7],
        [0, 2, 1, 4, 3, 7, 8, 5, 6],
        [0, 4, 3, 1, 2, 6, 7, 8, 5],
    ];
    let direction = DIRECTIONS
        .get(rotation as usize)
        .and_then(|row| row.get(gradient as usize))
        .copied()
        .unwrap_or_default();
    match direction {
        1 => [p, p, q, q],
        2 => [q, q, p, p],
        3 => [p, q, p, q],
        4 => [q, p, q, p],
        5 => [p, m, m, q],
        6 => [m, p, q, m],
        7 => [q, m, m, p],
        8 => [m, q, p, m],
        _ => [p; 4],
    }
}

fn lerp(a: [u8; 3], b: [u8; 3], pos: i64, last: i64) -> [u8; 3] {
    if last == 0 || a == b {
        return a;
    }
    std::array::from_fn(|i| {
        let start = i64::from(a[i]);
        (start + (i64::from(b[i]) - start) * pos / last) as u8
    })
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matrix::{Hash, Random, check};
    use crate::surface;

    fn mono(ink: &[(usize, usize, u8)]) -> MonoGlyph {
        mono_side(32, ink)
    }

    fn mono_side(side: usize, ink: &[(usize, usize, u8)]) -> MonoGlyph {
        let mut bytes = vec![255; side * side / 8];
        for &(x, y, value) in ink {
            bytes[y * side / 8 + x] = value;
        }
        MonoGlyph::from_bits(side, bytes)
    }

    #[test]
    fn glyph_native_alpha_reads_transparency_and_truncates_signed_colors() {
        let style = TextStyle {
            compose: true,
            antialias: true,
            ..TextStyle::default()
        };
        let color = [0, 173, 200];
        for (version, expected) in [
            (TextVersion::V247, [239, 57, 106, 252]),
            (TextVersion::V290, [238, 58, 106, 251]),
            (TextVersion::V481, [238, 58, 106, 251]),
            (TextVersion::V500, [238, 58, 106, 251]),
            (TextVersion::V555Nine, [238, 58, 106, 251]),
        ] {
            let mut dest = Pixel([255, 50, 100, 251]);
            apply(&mut dest, color, 16, &style, version);
            assert_eq!(dest.0, expected, "{version:?}");
        }
        let mut blank = Pixel([233, 99, 66, 0]);
        apply(&mut blank, color, 0, &style, TextVersion::V481);
        assert_eq!(blank.0, [0, 173, 200, 0]);
        let mut old = Pixel([23, 19, 131, 23]);
        apply(&mut old, color, 0, &style, TextVersion::V247);
        assert_eq!(old.0, [23, 19, 131, 23]);
    }

    #[test]
    fn glyph_native_mask_and_old_colors_have_distinct_version_rules() {
        let mask = mono(&[(0, 0, 0x7f), (0, 4, 0x7f), (0, 3, 0x46)]);
        let mut style = TextStyle {
            width: 3,
            height: 3,
            color: [203, 58, 17],
            color2: Some([12, 94, 79]),
            antialias: true,
            ..TextStyle::default()
        };
        for (version, alpha, lower) in [
            (TextVersion::V247, 64, [203, 58, 17]),
            (TextVersion::V290, 64, [203, 58, 17]),
            (TextVersion::V481, 72, [203, 58, 17]),
            (TextVersion::V500, 64, [108, 76, 48]),
            (TextVersion::V555Cross, 72, [203, 58, 17]),
        ] {
            let mut pixels = surface(8, 8, [9; 4]).unwrap();
            GlyphPaint {
                style: &style,
                version,
                set: 0,
                pitch: 1,
            }
            .stamp(&mut pixels, &mask, (2, 1));
            assert_eq!(
                pixels.get_pixel(2, 1).0,
                [203, 58, 17, alpha],
                "{version:?}"
            );
            assert_eq!(&pixels.get_pixel(2, 2).0[..3], &lower, "{version:?}");
            assert_eq!(
                pixels.get_pixel(5, 1)[3],
                if version.modern() { 9 } else { 0 }
            );
        }
        style.antialias = false;
        let mut pixels = surface(8, 8, [119, 27, 98, 208]).unwrap();
        let paint = GlyphPaint {
            style: &style,
            version: TextVersion::V290,
            set: 0,
            pitch: 1,
        };
        paint.stamp(&mut pixels, &mask, (2, 2));
        assert_eq!(pixels.get_pixel(2, 2).0, [203, 58, 17, 255]);
        assert_eq!(pixels.get_pixel(3, 2).0, [203, 58, 17, 0]);
        assert_eq!(pixels.get_pixel(4, 2).0, [119, 27, 98, 208]);

        style.antialias = true;
        style.compose = true;
        let mut pixels = surface(8, 8, [0; 4]).unwrap();
        let paint = GlyphPaint {
            style: &style,
            version: TextVersion::V290,
            set: 0,
            pitch: 1,
        };
        paint.stamp(&mut pixels, &mask, (2, 2));
        assert_eq!(pixels.get_pixel(2, 3).0, [108, 76, 48, 16]);
    }

    #[test]
    fn early_non_antialiased_text_samples_the_last_row_of_each_cell() {
        for (version, compose) in [
            (TextVersion::V247, false),
            (TextVersion::V247, true),
            (TextVersion::V290, false),
            (TextVersion::V290, true),
        ] {
            let style = TextStyle {
                width: 2,
                height: 2,
                color: [1, 2, 3],
                compose,
                ..TextStyle::default()
            };
            for (ink_row, alpha) in [(0, 0), (2, 0), (3, 255), (4, 0)] {
                let mut pixels = surface(8, 8, [0; 4]).unwrap();
                GlyphPaint {
                    style: &style,
                    version,
                    set: 0,
                    pitch: 0,
                }
                .stamp(&mut pixels, &mono(&[(0, ink_row, 0x0f)]), (1, 1));
                assert_eq!(
                    pixels.get_pixel(1, 1)[3],
                    alpha,
                    "{version:?} {compose} {ink_row}"
                );
            }
        }
    }

    #[test]
    fn glyph_native_offsets_and_rotation_preserve_axes_and_order() {
        let (offsets, amount) = TextVersion::V247.offsets(3);
        assert_eq!((offsets, amount), (&[(0, 0)][..], 0));
        let mask = mono(&[(0, 0, 0x7f), (0, 1, 0xbf)]);
        let mut style = TextStyle {
            width: 3,
            height: 5,
            color: [31, 99, 217],
            color2: Some([90, 42, 197]),
            compose: true,
            ..TextStyle::default()
        };
        for (v, set, corner, center) in [
            (TextVersion::V247, 11, 0, 0),
            (TextVersion::V290, 1, 0, 0),
            (TextVersion::V481, 1, 255, 255),
            (TextVersion::V555Cross, 1, 0, 255),
            (TextVersion::V555Nine, 11, 0, 0),
        ] {
            let mut pixels = surface(16, 16, [0; 4]).unwrap();
            GlyphPaint {
                style: &style,
                version: v,
                set,
                pitch: 0,
            }
            .stamp(&mut pixels, &mask, (5, 5));
            assert_eq!(pixels.get_pixel(6, 4)[3], corner, "{v:?}, SET={set}");
            assert_eq!(pixels.get_pixel(5, 5)[3], center, "{v:?}, SET={set}");
            if v == TextVersion::V555Nine {
                assert_eq!(pixels.get_pixel(6, 5)[3], 255);
                assert_eq!(pixels.get_pixel(5, 6)[3], 255);
                assert_eq!(pixels.get_pixel(6, 6)[3], 255);
            }
        }

        style.rotation = 1;
        style.gradient = 2;
        let mut pixels = surface(10, 10, [0; 4]).unwrap();
        GlyphPaint {
            style: &style,
            version: TextVersion::V481,
            set: 0,
            pitch: 0,
        }
        .stamp(&mut pixels, &mask, (2, 1));
        assert_eq!(pixels.get_pixel(6, 1).0, [90, 42, 197, 255]);
        assert_eq!(pixels.get_pixel(2, 1)[3], 0);
    }

    #[test]
    fn each_version_maps_rows_to_the_raster_with_its_own_ratio_and_limit() {
        use TextVersion::*;
        // Version, antialias, compose, size, raster side, ink row, drawn row.
        for (version, antialias, compose, (width, height), side, ink, drawn) in [
            (V247, true, true, (14, 15), 96, 57, Some(14)),
            (V290, true, false, (14, 15), 96, 57, Some(14)),
            (V290, true, true, (14, 15), 96, 52, Some(14)),
            (V481, true, true, (14, 15), 96, 52, Some(14)),
            (V500, true, true, (14, 15), 96, 52, Some(14)),
            (V481, true, false, (14, 15), 96, 57, None),
            (V481, false, true, (8, 8), 96, 3, Some(3)),
            (V481, false, true, (14, 21), 96, 3, Some(5)),
            // 290 stops at four times the width when it composes.
            (V290, true, true, (199, 3), 832, 800, None),
            (V290, true, true, (199, 3), 832, 400, Some(1)),
            (V481, true, true, (199, 3), 832, 800, Some(2)),
            // 500 stops at the height, or at four times the height.
            (V500, true, true, (16, 8), 128, 24, Some(3)),
            (V500, true, true, (16, 8), 128, 32, None),
            (V481, true, true, (16, 8), 128, 32, Some(4)),
            (V500, false, true, (16, 8), 128, 6, Some(3)),
            (V500, false, true, (16, 8), 128, 8, None),
            (V481, false, true, (16, 8), 128, 8, Some(4)),
        ] {
            let style = TextStyle {
                width,
                height,
                antialias,
                compose,
                ..TextStyle::default()
            };
            let mask = mono_side(side, &[(0, ink, 0)]);
            let mut pixels = surface(220, 30, [0; 4]).unwrap();
            GlyphPaint {
                style: &style,
                version,
                set: 0,
                pitch: 0,
            }
            .stamp(&mut pixels, &mask, (1, 1));
            let rows: Vec<_> = (0..29)
                .filter(|&y| pixels.get_pixel(1, 1 + y)[3] != 0)
                .collect();
            let expected: Vec<_> = drawn.into_iter().collect();
            assert_eq!(rows, expected, "{version:?} {width}x{height} row {ink}");
        }
    }

    #[test]
    fn outline_stamps_overwrite_each_other_in_the_native_order() {
        let style = TextStyle {
            width: 3,
            height: 3,
            color: [9, 8, 7],
            ..TextStyle::default()
        };
        let [left, right] = [0x7f, 0xdf].map(|ink| mono(&[(0, 0, ink)]));
        // Without composition a stamp also writes black around its ink, so
        // the listed ink is what the later stamps leave.
        let cross = TextVersion::V555Cross;
        let square = TextVersion::V555Nine;
        for (version, set, mask, ink) in [
            (cross, 1, &left, &[(4, 5), (5, 4)][..]),
            (cross, 1, &right, &[(6, 5), (7, 4), (7, 5), (7, 6), (8, 5)]),
            (square, 1, &left, &[(4, 4), (4, 5), (4, 6)]),
            (cross, 11, &left, &[(5, 6), (6, 5), (6, 6)]),
            (cross, 11, &right, &[(8, 5), (8, 6)]),
        ] {
            let mut pixels = surface(12, 12, [0; 4]).unwrap();
            GlyphPaint {
                style: &style,
                version,
                set,
                pitch: 0,
            }
            .stamp(&mut pixels, mask, (5, 5));
            let mut remaining: Vec<_> = pixels
                .enumerate_pixels()
                .filter(|pixel| pixel.2.0 == [9, 8, 7, 255])
                .map(|(x, y, _)| (x, y))
                .collect();
            remaining.sort_unstable();
            assert_eq!(remaining, ink, "{version:?} {set}");
        }
    }

    #[test]
    fn unknown_rotations_and_gradients_draw_upright_text_in_one_color() {
        let mask = mono(&[(0, 0, 0x7f), (0, 1, 0xbf)]);
        let draw = |gradient, rotation| {
            let style = TextStyle {
                width: 3,
                height: 5,
                color: [31, 99, 217],
                color2: Some([90, 42, 197]),
                gradient,
                rotation,
                compose: true,
                ..TextStyle::default()
            };
            let paint = GlyphPaint {
                style: &style,
                version: TextVersion::V481,
                set: 0,
                pitch: 0,
            };
            paint.check_size().unwrap();
            let mut pixels = surface(10, 10, [0; 4]).unwrap();
            paint.stamp(&mut pixels, &mask, (2, 1));
            pixels
        };
        let plain = draw(0, 0);
        assert!(plain.pixels().any(|pixel| pixel[3] != 0));
        for (gradient, rotation) in [(0, 4), (0, 255), (9, 0), (255, 4), (1, 4)] {
            assert!(draw(gradient, rotation) == plain, "{gradient} {rotation}");
        }
    }

    #[test]
    fn glyph_sizes_outside_the_raster_limits_are_errors() {
        use TextVersion::*;
        for version in [V247, V290, V481, V500, V555Nine, V555Cross] {
            let check = |width, height| {
                let style = TextStyle {
                    width,
                    height,
                    ..TextStyle::default()
                };
                let paint = GlyphPaint {
                    style: &style,
                    version,
                    set: 0,
                    pitch: 0,
                };
                paint.check_size().is_ok()
            };
            assert!(check(1, 1) && check(256, 256) && check(100, 1) && check(1, 256));
            for (width, height) in [(0, 9), (9, 0), (257, 9), (9, 257), (-1, 9), (9, -1)] {
                assert!(!check(width, height), "{version:?} {width} {height}");
            }
            // A native division by the integer aspect ratio.
            assert_eq!(check(101, 1), version.early());
        }
    }

    #[test]
    fn glyph_native_gradients_keep_corner_order_and_signed_midpoints() {
        let p = [14, 91, 233];
        let q = [89, 12, 60];
        let m = [51, 52, 147];
        let mut style = TextStyle {
            color: p,
            color2: Some(q),
            ..TextStyle::default()
        };
        let maps = [
            [p, p, p, p],
            [p, p, q, q],
            [q, q, p, p],
            [p, q, p, q],
            [q, p, q, p],
            [p, m, m, q],
            [m, p, q, m],
            [q, m, m, p],
            [m, q, p, m],
        ];
        let directions = [
            [0, 1, 2, 3, 4, 5, 6, 7, 8],
            [0, 3, 4, 2, 1, 8, 5, 6, 7],
            [0, 2, 1, 4, 3, 7, 8, 5, 6],
            [0, 4, 3, 1, 2, 6, 7, 8, 5],
        ];
        for (rotation, arrow) in directions.into_iter().enumerate() {
            for (grade, map) in arrow.into_iter().enumerate() {
                style.gradient = grade as u8;
                assert_eq!(colors(&style, TextVersion::V481, rotation as u8), maps[map]);
            }
        }
        style.color2 = None;
        assert_eq!(colors(&style, TextVersion::V481, 1), [p; 4]);
    }

    #[test]
    fn glyph_native_non_aa_distinguishes_opaque_black_from_untouched_pixels() {
        let mut style = TextStyle::default();
        let color = [103, 31, 202];
        for version in [TextVersion::V481, TextVersion::V500, TextVersion::V555Cross] {
            let mut pixel = Pixel([11, 22, 33, 44]);
            style.compose = true;
            apply(&mut pixel, color, 0, &style, version);
            assert_eq!(pixel.0, [11, 22, 33, 44]);
            style.compose = false;
            apply(&mut pixel, color, 0, &style, version);
            assert_eq!(pixel.0, [0, 0, 0, 255]);
            apply(&mut pixel, color, 255, &style, version);
            assert_eq!(pixel.0, [103, 31, 202, 255]);
        }
    }

    #[test]
    fn glyph_native_checks_each_shifted_rectangle_and_rotates_its_ink() {
        let mask = mono(&[(0, 0, 0x7f)]);
        let mut style = TextStyle {
            width: 3,
            height: 5,
            compose: true,
            ..TextStyle::default()
        };
        let mut pixels = surface(9, 8, [0; 4]).unwrap();
        GlyphPaint {
            style: &style,
            version: TextVersion::V555Cross,
            set: 1,
            pitch: 0,
        }
        .stamp(&mut pixels, &mask, (-1, 2));
        assert_eq!(pixels.get_pixel(0, 2)[3], 255);
        assert_eq!(pixels.get_pixel(0, 1)[3], 0);
        for (rotation, (x, y)) in [(0, (2, 1)), (1, (6, 1)), (2, (4, 5)), (3, (2, 3))] {
            style.rotation = rotation;
            let mut pixels = surface(9, 8, [0; 4]).unwrap();
            GlyphPaint {
                style: &style,
                version: TextVersion::V481,
                set: 0,
                pitch: 0,
            }
            .stamp(&mut pixels, &mask, (2, 1));
            assert_eq!(pixels.get_pixel(x, y)[3], 255, "{rotation}");
        }
    }

    #[test]
    fn glyph_native_advance_uses_the_byte_width_and_catalog_pitch() {
        let mask = mono(&[(1, 7, 0xdf)]);
        for version in [
            TextVersion::V247,
            TextVersion::V290,
            TextVersion::V481,
            TextVersion::V500,
            TextVersion::V555Nine,
            TextVersion::V555Cross,
        ] {
            let measure = |bytes, pitch| mask.measure(version, (19, 13), bytes, pitch);
            assert_eq!(measure(1, 0), (9, 13));
            assert_eq!(measure(2, 0), (19, 13));
            assert_eq!(measure(2, -1), (4, 4));
            // Bottom-up rasters measure down to the last ink row, top-down
            // rasters measure from the first ink row to the raster's end.
            let height = if version.early() { 6 } else { 10 };
            assert_eq!(measure(2, 1), (6, height), "{version:?}");
        }
        let mask = mono(&[(0, 20, 0x7f), (0, 25, 0x7f)]);
        assert_eq!(mask.measure(TextVersion::V290, (19, 13), 2, 1).1, 10);
        assert_eq!(mask.measure(TextVersion::V500, (19, 13), 2, 1).1, 7);
        let blank = mono(&[]);
        assert_eq!(blank.measure(TextVersion::V500, (19, 13), 2, 1), (4, 4));
        let style = TextStyle {
            width: 19,
            height: 13,
            ..TextStyle::default()
        };
        for version in [TextVersion::V290, TextVersion::V500] {
            assert_eq!(version.measure_size(&style), (19, 19));
        }
        for version in [TextVersion::V481, TextVersion::V555Cross] {
            assert_eq!(version.measure_size(&style), (19, 13));
        }
        assert_eq!(next_char(&[0xa6, 0x81, 0xe0]), Some(([0xa6, 0], 1)));
        assert_eq!(next_char(&[0xe0, 0x83, b'!']), Some(([0xe0, 0x83], 2)));
        assert_eq!(next_char(&[0xfc]), Some(([0xfc, 0], 2)));
        assert_eq!(next_char(&[]), None);
    }

    #[test]
    fn paired_odd_width_text_writes_the_adjacent_physical_row() {
        for (version, spill_y, untouched_y) in
            [(TextVersion::V290, 0, 3), (TextVersion::V500, 3, 0)]
        {
            for compose in [false, true] {
                let mut pixels = crate::surface(3, 4, [9, 11, 13, 0]).unwrap();
                let style = TextStyle {
                    width: 3,
                    height: 2,
                    color: [17, 33, 65],
                    color2: None,
                    compose,
                    antialias: true,
                    ..TextStyle::default()
                };
                GlyphPaint {
                    style: &style,
                    version,
                    set: 0,
                    pitch: 0,
                }
                .stamp(&mut pixels, &MonoGlyph::blank(), (0, 1));
                assert_eq!(pixels.get_pixel(0, spill_y).0, [17, 33, 65, 0]);
                assert_eq!(pixels.get_pixel(1, spill_y).0, [9, 11, 13, 0]);
                assert_eq!(pixels.get_pixel(0, untouched_y).0, [9, 11, 13, 0]);
            }
        }
    }

    #[test]
    fn four_leaf_paired_text_spills_channels_past_dib_row_padding() {
        for (width, spill) in [
            (25, [9, 17, 33, 0]),
            (26, [9, 11, 17, 0]),
            (27, [9, 11, 13, 100]),
            (28, [17, 33, 65, 0]),
        ] {
            let mut pixels = surface(width, 5, [9, 11, 13, 100]).unwrap();
            let style = TextStyle {
                width: 3,
                height: 3,
                color: [17, 33, 65],
                color2: None,
                compose: false,
                antialias: true,
                ..TextStyle::default()
            };
            GlyphPaint {
                style: &style,
                version: TextVersion::V247,
                set: 0,
                pitch: 0,
            }
            .stamp(&mut pixels, &mono(&[]), (width - 3, 1));
            assert_eq!(pixels.get_pixel(0, 0).0, spill, "width {width}");
            assert_eq!(pixels.get_pixel(1, 0).0, [9, 11, 13, 100]);
        }
    }

    fn edge_stamps(version: TextVersion, set: i32) -> u64 {
        let mut random = Random(0x1f83_d9ab_fb41_bd6b);
        let mut hash = Hash::new();
        for _ in 0..500 {
            let side = 64;
            let bits = (0..side * side / 8).map(|_| random.next() as u8).collect();
            let glyph = MonoGlyph::from_bits(side, bits);
            let mut byte = || random.next() as u8;
            let mut color = || [byte(), byte(), byte()];
            let (first, second) = (color(), color());
            let style = TextStyle {
                width: random.range(1, 9),
                height: random.range(1, 9),
                color: first,
                color2: random.next().is_multiple_of(2).then_some(second),
                gradient: random.range(0, 3) as u8,
                rotation: random.range(0, 3) as u8,
                antialias: !random.next().is_multiple_of(4),
                compose: random.next().is_multiple_of(2),
                ..TextStyle::default()
            };
            let size = (
                style.width + random.range(0, 4),
                style.height + random.range(0, 4),
            );
            let mut pixels = random.pixels(size);
            let pen = (
                size.0 - style.width - random.range(0, 1),
                random.range(0, size.1 - style.height),
            );
            let paint = GlyphPaint {
                style: &style,
                version,
                set,
                pitch: 0,
            };
            paint.stamp(&mut pixels, &glyph, pen);
            hash.add(&pixels);
        }
        hash.0
    }

    #[test]
    fn stamps_at_the_edges_match_their_hashes() {
        let versions = [
            TextVersion::V247,
            TextVersion::V290,
            TextVersion::V481,
            TextVersion::V500,
            TextVersion::V555Nine,
            TextVersion::V555Cross,
        ];
        for (set, expected) in [
            (
                0,
                [
                    0x4ae7_1162_e77b_5d19,
                    0x183a_0d41_4d7c_14e6,
                    0x76ec_8ef4_36ab_44b1,
                    0x0928_30ca_977f_c166,
                    0x76ec_8ef4_36ab_44b1,
                    0x76ec_8ef4_36ab_44b1,
                ],
            ),
            (
                2,
                [
                    0x4ae7_1162_e77b_5d19,
                    0xadce_1f25_c2b8_3820,
                    0x89aa_f07e_7821_477c,
                    0x6246_5856_2497_775b,
                    0x89aa_f07e_7821_477c,
                    0xce07_54e3_f18c_ff17,
                ],
            ),
        ] {
            let hashes = versions.map(|version| edge_stamps(version, set));
            check(&format!("SET {set}"), hashes, expected);
        }
    }
}
