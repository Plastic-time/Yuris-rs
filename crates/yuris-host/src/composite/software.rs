use std::{borrow::Cow, cell::Cell, io, ops::Range};

use crate::{Bitmap, Blend, Pixels, Rect};

/// State attached to the software row selected by the engine.
#[derive(Clone, Copy)]
pub struct SoftwareBlend {
    pub version: u32,
    pub opacity: u16,
    pub blend: Blend,
    pub source_alpha: bool,
    pub target_alpha: bool,
}

/// Registers that the engine's rows carry from one layer to the next.
#[derive(Clone, Copy, Default)]
pub(crate) struct Registers<'a> {
    /// The low products of 247's packed Normal group.
    pub(crate) products: Option<&'a Cell<[i32; 2]>>,
    /// The low half of MM3 in each 555 drawing worker. The rows are split
    /// between them.
    pub(crate) workers: Option<&'a [Cell<u32>]>,
}

pub fn blit_native(
    target: &mut Pixels,
    source: &Pixels,
    position: (i64, i64),
    clip: Rect,
    row: SoftwareBlend,
) {
    blit_native_rows(target, source, position, clip, row, Registers::default());
}

pub(crate) fn blit_native_rows(
    target: &mut Pixels,
    source: &Pixels,
    position: (i64, i64),
    clip: Rect,
    row: SoftwareBlend,
    registers: Registers<'_>,
) {
    let rows = Rows::of(source);
    draw_rows(
        target,
        (i64::from(source.width()), i64::from(source.height())),
        position,
        clip,
        row,
        (None, registers, Some(&rows)),
        |x, y| source.get_pixel(x, y).0,
    );
}

pub(crate) fn blit_native_solid(
    target: &mut Pixels,
    color: [u8; 4],
    size: (i64, i64),
    position: (i64, i64),
    clip: Rect,
    row: SoftwareBlend,
    registers: Registers<'_>,
) {
    let rows = Rows::solid(color, size.0.clamp(0, i64::from(target.width())) as usize);
    draw_rows(
        target,
        size,
        position,
        clip,
        row,
        (None, registers, Some(&rows)),
        |_, _| color,
    );
}

/// Draws a Four-leaf layer, optionally using another bitmap as inverse alpha.
/// A mismatched plane returns false, as the engine rejects it before drawing.
pub(crate) fn blit_four_leaf(
    target: &mut Pixels,
    source: &Bitmap,
    mask: Option<&Bitmap>,
    position: (i64, i64),
    clip: Rect,
    row: SoftwareBlend,
    registers: Registers<'_>,
) -> bool {
    let size = source.size();
    if mask.is_some_and(|mask| size != mask.size()) {
        return false;
    }
    let row = SoftwareBlend {
        version: 247,
        source_alpha: mask.is_some() || row.source_alpha,
        ..row
    };
    draw_rows(
        target,
        size,
        position,
        clip,
        row,
        (mask, registers, None),
        |x, y| source.pixel((i64::from(x), i64::from(y))).unwrap(),
    );
    true
}

fn draw_rows(
    target: &mut Pixels,
    size: (i64, i64),
    position: (i64, i64),
    clip: Rect,
    row: SoftwareBlend,
    (legacy_mask, registers, source_rows): (Option<&Bitmap>, Registers<'_>, Option<&Rows<'_>>),
    pixel: impl Fn(u32, u32) -> [u8; 4],
) {
    let (x, y) = position;
    let bounds = Rect::new(x, y, size.0, size.1)
        .intersect(clip)
        .intersect(Rect::image(target));
    if row.opacity == 0 || bounds.left >= bounds.right || bounds.top >= bounds.bottom {
        return;
    }

    let width = i64::from(target.width());
    let Registers { products, workers } = registers;
    let mut normal_low = products.map_or([0; 2], Cell::get);
    let mut legacy_current = [0; 2];
    // The 247 and 290 targets are DIBs, drawn from their first row in memory,
    // which is the lowest one.
    let bottom_up = matches!(row.version, 247 | 290);
    let rows = bounds.bottom - bounds.top;
    // 555 gives worker j the clipped rows H*j/N..H*(j+1)/N (0x406224), and
    // each worker keeps its own MM3 between layers and frames.
    let slices = workers.map_or(1, |workers| workers.len().max(1) as i64);
    for slice in 0..slices {
        let worker = workers.and_then(|workers| workers.get(slice as usize));
        let mut mm3 = worker.map_or(0, Cell::get);
        for index in rows * slice / slices..rows * (slice + 1) / slices {
            let (dy, memory_row) = if bottom_up {
                let dy = bounds.bottom - 1 - index;
                (dy, i64::from(target.height()) - 1 - dy)
            } else {
                (bounds.top + index, bounds.top + index)
            };
            if let Some(source_rows) = source_rows.filter(|_| row.version != 247) {
                let start = (4 * (width * dy + bounds.left)) as usize;
                let end = (4 * (width * dy + bounds.right)) as usize;
                let pair_start = bounds.left + ((width * memory_row + bounds.left) & 1);
                let pairs = pair_start..bounds.right - (bounds.right - pair_start) % 2;
                let pairs =
                    (pairs.start - bounds.left) as usize..(pairs.end - bounds.left) as usize;
                let source = source_rows.row(dy - y, bounds.left - x..bounds.right - x);
                let target = (**target)[start..end].as_chunks_mut::<4>().0;
                bgra_row(target, source, row, pairs, &mut mm3);
                continue;
            }
            let row_bytes = 3 * (bounds.right - bounds.left);
            let legacy_end = row_bytes - row_bytes % 4;
            for dx in bounds.left..bounds.right {
                let (src_x, src_y) = (dx - x, dy - y);
                let src = pixel(src_x as u32, src_y as u32);
                let dst = &mut target.get_pixel_mut(dx as u32, dy as u32).0;
                let offset = 3 * (dx - bounds.left);
                let inverse = if let Some(mask) = legacy_mask {
                    let [r, g, b, _] = mask.pixel((src_x, src_y)).unwrap();
                    [r, g, b]
                } else {
                    [255 - src[3]; 3]
                };
                paint_247(
                    dst,
                    (src, inverse),
                    row,
                    offset,
                    legacy_end,
                    &mut normal_low,
                    &mut legacy_current,
                );
                if !row.target_alpha {
                    dst[3] = 255;
                }
            }
        }
        if let Some(worker) = worker {
            worker.set(mm3);
        }
    }
    if let Some(products) = products {
        products.set(normal_low);
    }
}

/// A bitmap's pixels by row.
pub(crate) struct Rows<'a> {
    pixels: Cow<'a, [[u8; 4]]>,
    /// Zero repeats the first row.
    width: usize,
}

impl<'a> Rows<'a> {
    pub(crate) fn of(source: &'a Pixels) -> Self {
        Self {
            pixels: Cow::Borrowed(source.as_raw().as_chunks::<4>().0),
            width: source.width() as usize,
        }
    }

    /// Rows of one color. Only their first `width` pixels can be read.
    pub(crate) fn solid(color: [u8; 4], width: usize) -> Self {
        Self {
            pixels: Cow::Owned(vec![color; width]),
            width: 0,
        }
    }

    pub(crate) fn row(&self, y: i64, x: Range<i64>) -> &[[u8; 4]] {
        if self.width == 0 {
            return &self.pixels[..(x.end - x.start) as usize];
        }
        let start = y as usize * self.width;
        &self.pixels[start + x.start as usize..start + x.end as usize]
    }
}

/// Draws one BGRA row. `pairs` holds the pixels that pair from an even
/// address. Add and Screen pair from the row's first pixel instead. The
/// common rows have a loop of their own with the same result.
fn bgra_row(
    target: &mut [[u8; 4]],
    source: &[[u8; 4]],
    row: SoftwareBlend,
    pairs: Range<usize>,
    mm3: &mut u32,
) {
    let packed = row.blend == Blend::Normal && !(row.source_alpha && row.version == 500);
    if !packed {
        return paint_row(target, source, row, pairs, mm3);
    }
    if row.opacity >= 256 && !row.source_alpha {
        target.copy_from_slice(source);
        return finish_row(target, row);
    }
    if row.opacity == 128 && !row.source_alpha || pairs.is_empty() {
        return paint_row(target, source, row, pairs, mm3);
    }
    let edges = [0..pairs.start, pairs.end..target.len()];
    for edge in edges {
        paint_row(&mut target[edge.clone()], &source[edge], row, 0..0, mm3);
    }
    let (target, source) = (&mut target[pairs.clone()], &source[pairs]);
    if row.opacity >= 256 {
        marked_pairs(target, source, row, mm3);
    } else {
        // Only the last pixel's MM3 survives.
        let last = target.len() - 1;
        let mut pixel = target[last];
        paint_bgra(&mut pixel, source[last], row, true, mm3, None);
        let opacity = row.opacity;
        if row.source_alpha {
            for (dst, src) in target.iter_mut().zip(source) {
                let weight = (u16::from(src[3]) * opacity) >> 8;
                for (d, &s) in dst.iter_mut().zip(src) {
                    let source = (u16::from(s) * (weight + 1)) >> 8;
                    let kept = (u16::from(*d) * (256 - weight)) >> 8;
                    *d = (source + kept).min(255) as u8;
                }
            }
        } else {
            for (dst, src) in target.iter_mut().zip(source) {
                for (d, &s) in dst.iter_mut().zip(src) {
                    let kept = u16::from(*d) * (256 - opacity);
                    *d = ((u16::from(s) * opacity + kept) >> 8) as u8;
                }
            }
        }
    }
    finish_row(target, row);
}

/// The packed loop of a full Normal row with source alpha outside 500. Most
/// pixels of a picture are clear or solid. A clear one keeps the destination
/// and leaves it in MM3, and a solid one stores the source and leaves zero,
/// whatever MM3 held before.
fn marked_pairs(target: &mut [[u8; 4]], source: &[[u8; 4]], row: SoftwareBlend, mm3: &mut u32) {
    for (target, source) in target.chunks_mut(8).zip(source.chunks(8)) {
        let [any, all] = source.iter().fold([0, 255], |[any, all], color| {
            [any | color[3], all & color[3]]
        });
        if any == 0 {
            let [_, green, blue, _] = target[target.len() - 1];
            *mm3 = packed_low(blue.into(), green.into());
        } else if all == 255 {
            target.copy_from_slice(source);
            *mm3 = 0;
        } else {
            for (dst, &color) in target.iter_mut().zip(source) {
                paint_bgra(dst, color, row, true, mm3, None);
            }
        }
    }
}

fn finish_row(target: &mut [[u8; 4]], row: SoftwareBlend) {
    if !row.target_alpha {
        for pixel in target {
            pixel[3] = 255;
        }
    }
}

/// Any row, or an unpaired part of a Normal row, pixel by pixel.
fn paint_row(
    target: &mut [[u8; 4]],
    source: &[[u8; 4]],
    row: SoftwareBlend,
    pairs: Range<usize>,
    mm3: &mut u32,
) {
    let mut screen_low = [0; 2];
    let screen_end = target.len() - target.len() % 2;
    for (index, (dst, &color)) in target.iter_mut().zip(source).enumerate() {
        let screen_pair = (index < screen_end).then(|| &mut screen_low[index & 1]);
        paint_bgra(dst, color, row, pairs.contains(&index), mm3, screen_pair);
        if !row.target_alpha {
            dst[3] = 255;
        }
    }
}

fn step(delta: i32, weight: i32) -> i32 {
    (delta * weight) >> 8
}

/// MM3 keeps four words in blue, green, red, alpha order. The rows read
/// only its low half, blue and green, and the packed marked Normal row takes
/// its bytes as the low bytes of the next destination words.
fn packed_low(blue: i32, green: i32) -> u32 {
    u32::from(blue as u16) | u32::from(green as u16) << 16
}

/// The bytes of the low half of MM3 under each RGBA channel.
fn low_channels(mm3: u32) -> [i32; 4] {
    let [blue, blue_high, green, green_high] = mm3.to_le_bytes().map(i32::from);
    [green, blue_high, blue, green_high]
}

/// Paints one pixel. `mm3` is the low half of the worker's MM3, which the
/// 555 rows below read or leave behind in their packed loops.
#[inline(always)]
fn paint_bgra(
    target: &mut [u8; 4],
    source: [u8; 4],
    row: SoftwareBlend,
    paired: bool,
    mm3: &mut u32,
    screen_low: Option<&mut u32>,
) {
    let dst = target.map(i32::from);
    let src = source.map(i32::from);
    let opacity = i32::from(row.opacity.min(256));
    let alpha = src[3];
    let weight = if row.source_alpha {
        step(alpha + 1, opacity)
    } else {
        opacity
    };
    // Rows that take pairs from the start of the row.
    let row_pair = screen_low.is_some();
    match row.blend {
        Blend::Normal if !row.source_alpha => {
            *target = std::array::from_fn(|i| {
                let (d, s) = (dst[i], src[i]);
                if opacity == 128 && paired {
                    ((d + s + 1) >> 1) as u8
                } else {
                    (d + step(s - d, opacity)) as u8
                }
            });
            // 0x401538 leaves each pair's second pixel in MM3: the signed
            // change below 128 (0x4015fe), the result above it (0x4016f4).
            // Half opacity averages without it, and full opacity copies.
            if paired && opacity < 128 {
                *mm3 = packed_low(
                    step(src[2] - dst[2], opacity),
                    step(src[1] - dst[1], opacity),
                );
            } else if paired && opacity > 128 && opacity < 256 {
                *mm3 = packed_low(target[2].into(), target[1].into());
            }
        }
        Blend::Normal if paired => {
            let effective = step(alpha, opacity);
            let mut product = [0; 4];
            if row.version == 500 {
                let low = if opacity == 256 { src[0] } else { 0 };
                let sw = effective * 256 + low;
                let dw = (255 - effective) * 256 + low;
                for i in 0..4 {
                    target[i] = (((src[i] * sw) >> 16) + ((dst[i] * dw) >> 16)) as u8;
                }
            } else {
                // The full row reads the old MM3 bytes (0x402476) and leaves
                // its products; the partial row 0x40201c leaves the result.
                let low = if opacity == 256 {
                    low_channels(*mm3)
                } else {
                    [0; 4]
                };
                for i in 0..4 {
                    product[i] = ((dst[i] * 256 + low[i]) * (256 - effective)) >> 16;
                    target[i] = (step(src[i], effective + 1) + product[i]).min(255) as u8;
                }
                *mm3 = if opacity == 256 {
                    packed_low(product[2], product[1])
                } else {
                    packed_low(target[2].into(), target[1].into())
                };
            }
        }
        Blend::Normal => {
            // The alpha row's prefix and last pixel each use one signed shift.
            let weight = step(alpha, opacity) + 1;
            for i in 0..3 {
                target[i] = (dst[i] + step(src[i] - dst[i], weight)) as u8;
            }
        }
        Blend::Add if !row.source_alpha => {
            // Add and Screen both take pairs from the start of the row.
            // The last Add pixel scales the already saturated difference.
            *target = if row_pair {
                std::array::from_fn(|i| (dst[i] + step(src[i], opacity)).min(255) as u8)
            } else {
                std::array::from_fn(|i| {
                    let delta = src[i].min(255 - dst[i]);
                    (dst[i] + step(delta, opacity)) as u8
                })
            };
        }
        Blend::Add => {
            let weight = if matches!(row.version, 481 | 555) {
                step((alpha + 1).min(255), opacity)
            } else {
                weight
            };
            for i in 0..3 {
                let delta = src[i].min(255 - dst[i]);
                target[i] = (dst[i] + step(delta, weight)) as u8;
            }
        }
        Blend::Multiply if !row.source_alpha && opacity == 256 => {
            *target = std::array::from_fn(|i| step(dst[i], src[i] + 1) as u8);
        }
        Blend::Screen if !row.source_alpha && opacity == 256 && row_pair => {
            let low = screen_low.expect("paired Screen row");
            let previous = low_channels(*low);
            let mut product = [0; 4];
            for i in 0..4 {
                let source_weight = src[i] + i32::from(row.version != 500);
                product[i] = ((dst[i] * 256 + previous[i]) * source_weight) >> 16;
                target[i] = (dst[i] + (src[i] - product[i]).max(0)).min(255) as u8;
            }
            *low = packed_low(product[2], product[1]);
            // The 555 row leaves the result in MM3 (0x413b58).
            *mm3 = packed_low(target[2].into(), target[1].into());
        }
        _ => {
            let channels = if row.source_alpha { 3 } else { 4 };
            for i in 0..channels {
                let change = row.blend.channel(src[i] as u32, dst[i] as u32) as i32 - dst[i];
                let change = if row.blend == Blend::Difference && !row.source_alpha {
                    change * weight / 256
                } else {
                    step(change, weight)
                };
                target[i] = (dst[i] + change) as u8;
            }
            // The full unmarked 555 rows leave the source (LinearBurn,
            // 0x415850) or twice the source (LinearLight, 0x4166fc).
            if !row.source_alpha && opacity == 256 && row_pair {
                match row.blend {
                    Blend::LinearBurn => *mm3 = packed_low(src[2], src[1]),
                    Blend::LinearLight => *mm3 = packed_low(2 * src[2], 2 * src[1]),
                    _ => {}
                }
            }
        }
    }
}

fn paint_247(
    target: &mut [u8; 4],
    (source, inverse_alpha): ([u8; 4], [u8; 3]),
    row: SoftwareBlend,
    offset: i64,
    packed_end: i64,
    previous: &mut [i32; 2],
    current: &mut [i32; 2],
) {
    let opacity = i32::from(row.opacity.min(256));
    let complement = 256 - opacity;
    for i in [2, 1, 0] {
        let inverse = i32::from(inverse_alpha[i]);
        let alpha = 255 - inverse;
        let byte = offset + (2 - i) as i64;
        let packed = byte < packed_end;
        let (d, s) = (i32::from(target[i]), i32::from(source[i]));
        let mixed = row.blend.channel(s as u32, d as u32) as i32;
        let change = mixed - d;
        let value = if row.source_alpha {
            match row.blend {
                Blend::Normal => {
                    if opacity == 256 {
                        let lane = byte as usize % 4;
                        let low = if packed && lane.is_multiple_of(2) {
                            previous[lane / 2]
                        } else {
                            0
                        };
                        let product = ((s * 256 + low) * (alpha + 1)) >> 16;
                        if packed && lane < 2 {
                            current[lane] = product;
                        } else if packed && lane == 3 {
                            *previous = *current;
                        }
                        (step(d, inverse + 1) + product).min(255)
                    } else if packed {
                        let weight = step(alpha, opacity);
                        let lane = byte as usize % 4;
                        if lane < 2 {
                            current[lane] = weight + 1;
                        } else if lane == 3 {
                            *previous = *current;
                        }
                        (step(d, 256 - weight) + step(s, weight + 1)).min(255)
                    } else {
                        // The packed prologue replaces the saved complement
                        // with A. A row shorter than four bytes skips it.
                        let mix = if packed_end != 0 { opacity } else { complement };
                        let inverse = inverse + step(alpha, mix);
                        step(d, inverse + 1) + step(s, 256 - inverse)
                    }
                }
                Blend::Multiply | Blend::Screen => {
                    let inverse = inverse + step(alpha, complement);
                    let mixed = if row.blend == Blend::Multiply {
                        step(s, d)
                    } else {
                        255 - step(255 - s, 255 - d)
                    };
                    step(d, inverse + 1) + step(mixed, 256 - inverse)
                }
                Blend::Difference if opacity == 256 => d + change * alpha / 256,
                Blend::Difference => d + step(change, alpha) * opacity / 256,
                _ => d + step(step(change, alpha), opacity),
            }
        } else if row.blend == Blend::Normal && opacity == 128 && packed {
            d + (s >> 1) - (d >> 1)
        } else if row.blend == Blend::Difference {
            d + change * opacity / 256
        } else {
            d + step(change, opacity)
        };
        target[i] = value as u8;
    }
}

/// Draws CGACT MERGE or MERGE2 onto the destination bitmap. MERGE2 supplies
/// the destination's layer opacity before the source is merged.
pub fn merge_native(
    target: &mut Bitmap,
    source: &Bitmap,
    position: (i64, i64),
    source_opacity: u16,
    target_opacity: Option<u16>,
    version: u32,
    source_blend: Blend,
) -> io::Result<()> {
    let source_opacity = i32::from(source_opacity.min(256));
    if source_opacity == 0 && (target_opacity.is_none() || version == 247) {
        return Ok(());
    }
    let (width, height) = source.size();
    let (tw, th) = target.size();
    let area = Rect::new(position.0, position.1, width, height).intersect(Rect::new(0, 0, tw, th));
    if version == 247 {
        let source_alpha = source.has_alpha();
        let target_alpha = target.has_alpha();
        let output = target.pixels_mut()?;
        if target_alpha {
            for y in area.top..area.bottom {
                for x in area.left..area.right {
                    let src = source.pixel((x - position.0, y - position.1)).unwrap();
                    let dst = &mut output.get_pixel_mut(x as u32, y as u32).0;
                    merge_247_pixel(dst, src, source_opacity, source_alpha);
                }
            }
            target.mark_alpha();
        } else {
            let row = SoftwareBlend {
                version,
                opacity: source_opacity as u16,
                blend: source_blend,
                source_alpha,
                target_alpha: false,
            };
            draw_rows(
                output,
                (width, height),
                position,
                area,
                row,
                (None, Registers::default(), None),
                |x, y| source.pixel((i64::from(x), i64::from(y))).unwrap(),
            );
        }
        return Ok(());
    }
    let output = target.pixels_mut()?;
    let target_opacity = target_opacity.map(|a| i32::from(a.min(256)));
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let src = source.pixel((x - position.0, y - position.1)).unwrap();
            let dst = &mut output.get_pixel_mut(x as u32, y as u32).0;
            merge_pixel(dst, src, source_opacity, target_opacity, version);
        }
    }
    target.mark_alpha();
    Ok(())
}

fn merge_247_pixel(dst: &mut [u8; 4], src: [u8; 4], opacity: i32, source_marked: bool) {
    let source_alpha = if source_marked {
        i32::from(src[3])
    } else {
        255
    };
    let inverse = 255 - i32::from(dst[3]);
    let inverse = if source_marked && opacity == 256 {
        step(inverse, 256 - source_alpha)
    } else {
        let coverage = if source_marked {
            step(source_alpha + 1, opacity)
        } else {
            opacity
        };
        inverse - step(inverse, coverage)
    };
    dst[3] = (255 - inverse) as u8;
    for i in 0..3 {
        let delta = (i32::from(src[i]) - i32::from(dst[i])) * source_alpha / (256 - inverse);
        dst[i] = (i32::from(dst[i]) + delta * opacity / 256) as u8;
    }
}

fn merge_pixel(dst: &mut [u8; 4], src: [u8; 4], sa: i32, da: Option<i32>, version: u32) {
    let source_alpha = i32::from(src[3]);
    let mut target_alpha = i32::from(dst[3]);
    if let Some(da) = da {
        target_alpha = step(target_alpha, da);
    }
    let merge2_partial = matches!(version, 481 | 555) && da.is_some() && sa != 256;
    let overlap = if merge2_partial {
        step(source_alpha + 1, target_alpha)
    } else {
        source_alpha * target_alpha / 255
    };
    let alpha = target_alpha + step(source_alpha - overlap, sa);
    dst[3] = alpha as u8;
    for i in 0..3 {
        let delta = i32::from(src[i]) - i32::from(dst[i]);
        let change = if merge2_partial {
            step(delta, sa) * source_alpha / (alpha + 1)
        } else if alpha == 0 {
            0
        } else {
            (((source_alpha * 256) / alpha) * sa * delta) >> 16
        };
        dst[i] = (i32::from(dst[i]) + change) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface;

    #[test]
    fn four_leaf_merge_carries_packed_alpha_products_in_dib_row_order() {
        for (width, expected) in [
            (2, 0x0b57_0f64_ebc9_e92c),
            (6, 0xc816_b87d_f1ab_e3de),
            (9, 0x5e89_cec6_ccc1_ad29),
            (33, 0x77f4_d071_8b6f_91cd),
            (100, 0x6fa2_e1de_26ce_efb5),
        ] {
            let mut seed = 0x78b1_36c3u32;
            let mut byte = || {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            };
            let source = Pixels::from_fn(width, 5, |_, _| {
                crate::Pixel(std::array::from_fn(|_| byte()))
            });
            let target = Pixels::from_fn(width, 5, |_, _| {
                let mut rgba = std::array::from_fn(|_| byte());
                rgba[3] = 255;
                crate::Pixel(rgba)
            });
            let source = Bitmap::with_native_alpha(source, true);
            let mut target = Bitmap::with_native_alpha(target, false);
            merge_native(&mut target, &source, (0, 0), 256, None, 247, Blend::Normal).unwrap();
            let hash = target
                .pixels_mut()
                .unwrap()
                .as_raw()
                .iter()
                .fold(0xcbf2_9ce4_8422_2325u64, |hash, &byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
                });
            assert_eq!(hash, expected, "width {width}");
        }
    }

    #[test]
    fn normal_rows_match_the_general_row() {
        let mut seed = 0x1f3d_5b79u32;
        let mut byte = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        };
        for case in 0..6000 {
            let width = 1 + usize::from(byte() % 40);
            let uniform = byte() % 3;
            let source: Vec<[u8; 4]> = (0..width)
                .map(|_| {
                    let alpha = match uniform {
                        0 => 0,
                        1 => 255,
                        _ => [0, 255, 1, 254, byte()][usize::from(byte() % 5)],
                    };
                    [byte(), byte(), byte(), alpha]
                })
                .collect();
            let target: Vec<[u8; 4]> = (0..width)
                .map(|_| std::array::from_fn(|_| byte()))
                .collect();
            let first = usize::from(byte() & 1);
            let pairs = || first..width - (width - first) % 2;
            let start = u32::from_ne_bytes(std::array::from_fn(|_| byte()));
            let opacity = [256, 300, 1, 127, 128, 129, 255, byte().max(1).into()];
            for (version, opacity) in [290, 481, 500, 555]
                .into_iter()
                .flat_map(|version| opacity.map(|opacity| (version, opacity)))
            {
                let row = SoftwareBlend {
                    version,
                    opacity,
                    blend: Blend::Normal,
                    source_alpha: case % 2 == 0,
                    target_alpha: case % 3 == 0,
                };
                let (mut expected, mut expected_mm3) = (target.clone(), start);
                paint_row(&mut expected, &source, row, pairs(), &mut expected_mm3);
                let (mut actual, mut mm3) = (target.clone(), start);
                bgra_row(&mut actual, &source, row, pairs(), &mut mm3);
                assert_eq!(
                    (actual, mm3),
                    (expected, expected_mm3),
                    "{case} {version} {opacity}"
                );
            }
        }
    }

    fn pixels(
        width: i64,
        src: [u8; 4],
        dst: [u8; 4],
        version: u32,
        blend: Blend,
        opacity: u16,
        source_alpha: bool,
    ) -> Vec<[u8; 4]> {
        let source = surface(width, 1, src).unwrap();
        let mut target = surface(width, 1, dst).unwrap();
        let clip = Rect::image(&target);
        blit_native(
            &mut target,
            &source,
            (0, 0),
            clip,
            SoftwareBlend {
                version,
                opacity,
                blend,
                source_alpha,
                target_alpha: true,
            },
        );
        target.pixels().map(|p| p.0).collect()
    }

    #[test]
    fn unmarked_normal_averages_only_the_aligned_pixel_pairs_at_half_opacity() {
        let mut target = surface(5, 1, [200, 42, 77, 188]).unwrap();
        let row = SoftwareBlend {
            version: 481,
            opacity: 128,
            blend: Blend::Normal,
            source_alpha: false,
            target_alpha: true,
        };
        blit_native_solid(
            &mut target,
            [5, 77, 199, 111],
            (5, 1),
            (0, 0),
            Rect::new(1, 0, 3, 1),
            row,
            Registers::default(),
        );
        let old = [200, 42, 77, 188];
        let scalar = [102, 59, 138, 149];
        let pair = [103, 60, 138, 150];
        assert_eq!(
            target.pixels().map(|p| p.0).collect::<Vec<_>>(),
            [old, scalar, pair, pair, old]
        );
    }

    #[test]
    fn marked_normal_keeps_native_pair_and_tail_weights_and_alpha() {
        let src = [199, 57, 117, 95];
        let dst = [33, 123, 245, 181];
        for version in [290, 481, 500, 555] {
            let (full, partial) = if version == 500 {
                ([94, 98, 196, 148], [73, 105, 211, 158])
            } else {
                ([94, 98, 197, 148], [74, 106, 212, 159])
            };
            assert_eq!(
                pixels(3, src, dst, version, Blend::Normal, 256, true),
                [full, full, [95, 98, 197, 181]],
                "{version}"
            );
            assert_eq!(
                pixels(3, src, dst, version, Blend::Normal, 173, true),
                [partial, partial, [75, 106, 212, 181]],
                "{version}"
            );
        }
    }

    #[test]
    fn add_scales_the_source_or_the_saturated_change_in_the_selected_row() {
        let src = [173, 91, 237, 255];
        let dst = [200, 75, 17, 207];
        for version in [290, 481, 500, 555] {
            assert_eq!(
                pixels(1, src, dst, version, Blend::Add, 173, false),
                [[237, 136, 177, 239]],
                "{version}"
            );
            assert_eq!(
                pixels(3, src, dst, version, Blend::Add, 173, false),
                [
                    [255, 136, 177, 255],
                    [255, 136, 177, 255],
                    [237, 136, 177, 239]
                ],
                "{version}"
            );
            assert_eq!(
                pixels(1, src, dst, version, Blend::Add, 256, false),
                [[255, 166, 254, 255]]
            );
            let (full, partial) = if matches!(version, 481 | 555) {
                ([254, 165, 253, 207], [236, 136, 176, 207])
            } else {
                ([255, 166, 254, 207], [237, 136, 177, 207])
            };
            assert_eq!(pixels(1, src, dst, version, Blend::Add, 256, true), [full]);
            assert_eq!(
                pixels(1, src, dst, version, Blend::Add, 173, true),
                [partial]
            );
        }
        assert_eq!(
            pixels(3, src, dst, 247, Blend::Add, 173, false),
            [[237, 136, 177, 207]; 3]
        );
    }

    #[test]
    fn unmarked_full_multiply_uses_the_packed_worker_in_bgra_builds() {
        let src = [190, 255, 0, 173];
        let dst = [173, 47, 199, 211];
        for version in [290, 481, 500, 555] {
            assert_eq!(
                pixels(3, src, dst, version, Blend::Multiply, 256, false),
                [[129, 47, 0, 143]; 3],
                "{version}"
            );
        }
        assert_eq!(
            pixels(1, src, dst, 247, Blend::Multiply, 256, false),
            [[128, 47, 0, 211]]
        );
    }

    #[test]
    fn unmarked_bgra_workers_blend_the_stored_alpha_byte() {
        for (blend, opacity, source, target, expected) in [
            (
                Blend::Subtract,
                256,
                [119, 57, 255, 130],
                [212, 11, 52, 14],
                [0, 46, 203, 116],
            ),
            (
                Blend::Multiply,
                1,
                [254, 186, 176, 70],
                [9, 232, 139, 153],
                [8, 231, 138, 152],
            ),
            (
                Blend::Difference,
                256,
                [106, 1, 45, 49],
                [129, 1, 18, 183],
                [23, 0, 27, 134],
            ),
            (
                Blend::ColorBurn,
                1,
                [176, 163, 1, 160],
                [128, 254, 129, 168],
                [127, 254, 128, 167],
            ),
        ] {
            assert_eq!(
                pixels(1, source, target, 555, blend, opacity, false),
                [expected],
                "{blend:?}"
            );
        }
    }

    // drapri.exe 0x406224 gives worker j rows H*j/4..H*(j+1)/4, and the
    // packed marked Normal row (table 0x789a40 entry 0x412d34) reads the
    // worker's MM3 (0x402476). Each row was run under Unicorn with that
    // worker's MM3 preset.
    #[test]
    fn each_drawing_worker_reads_and_keeps_its_own_mm3() {
        let dst = [[249, 145, 112, 255], [102, 252, 120, 255]];
        let src = [[217, 231, 187, 140], [96, 246, 37, 209]];
        let source = Pixels::from_fn(2, 4, |x, _| crate::Pixel(src[x as usize]));
        let mut target = Pixels::from_fn(2, 4, |x, _| crate::Pixel(dst[x as usize]));
        let workers = [0xd73e_cd63, 0xff87_6918, 0xf9ee_f8db, 0x41ad_fe67].map(Cell::new);
        let row = SoftwareBlend {
            version: 555,
            opacity: 256,
            blend: Blend::Normal,
            source_alpha: true,
            target_alpha: true,
        };
        let clip = Rect::image(&target);
        let registers = Registers {
            workers: Some(&workers),
            ..Registers::default()
        };
        blit_native_rows(&mut target, &source, (0, 0), clip, row, registers);
        let rows: Vec<_> = (0..4)
            .map(|y| [target.get_pixel(0, y).0, target.get_pixel(1, y).0])
            .collect();
        let second = [96, 247, 52, 217];
        assert_eq!(
            rows,
            [
                [[231, 193, 152, 192], second],
                [[232, 192, 152, 192], second],
                [[232, 193, 153, 192], second],
                [[232, 193, 152, 192], second],
            ]
        );
        assert_eq!(workers.map(|worker| worker.get()), [0x2e_0016; 4]);
    }

    // Four pixels drawn at x=1 of an aligned six-pixel row, with 0x5a5a5a5a
    // in MM3 before the row. Pixels and the MM3 left behind are drapri.exe's
    // rows from the tables at 0x789a40 (marked) and 0x7899a0 (unmarked),
    // run under Unicorn; the entry is given with each case.
    #[test]
    fn each_555_row_leaves_its_own_value_in_mm3() {
        let dst = [
            [28, 46, 43, 255],
            [184, 86, 157, 255],
            [128, 108, 18, 255],
            [81, 220, 201, 255],
            [190, 227, 137, 255],
            [18, 14, 186, 255],
        ];
        let src = [
            [238, 163, 194, 216],
            [84, 90, 120, 118],
            [12, 90, 166, 88],
            [69, 184, 93, 228],
        ];
        let sentinel = 0x5a5a_5a5a;
        for (entry, blend, marked, opacity, mm3, drawn) in [
            (
                0x412d34,
                Blend::Normal,
                true,
                256,
                0x90_0083,
                [
                    [229, 151, 188, 255],
                    [108, 99, 64, 191],
                    [57, 175, 188, 197],
                    [81, 188, 97, 255],
                ],
            ),
            (
                0x412d4c,
                Blend::Normal,
                true,
                173,
                0xbe_00c0,
                [
                    [214, 129, 178, 255],
                    [114, 102, 49, 212],
                    [64, 190, 192, 216],
                    [116, 200, 110, 255],
                ],
            ),
            (
                0x412d18,
                Blend::Normal,
                false,
                77,
                0xffd8_fff5,
                [
                    [200, 109, 168, 243],
                    [114, 102, 48, 213],
                    [60, 180, 190, 204],
                    [153, 214, 123, 246],
                ],
            ),
            (
                0x412d18,
                Blend::Normal,
                false,
                128,
                sentinel,
                [
                    [211, 124, 175, 235],
                    [106, 99, 69, 187],
                    [47, 155, 184, 172],
                    [129, 205, 115, 241],
                ],
            ),
            (
                0x412d18,
                Blend::Normal,
                false,
                201,
                0x75_00ad,
                [
                    [226, 146, 186, 224],
                    [93, 93, 98, 147],
                    [26, 117, 173, 123],
                    [94, 193, 102, 233],
                ],
            ),
            (0x412d00, Blend::Normal, false, 256, sentinel, src),
            (
                0x413b58,
                Blend::Screen,
                false,
                256,
                0xf7_00b4,
                [
                    [251, 194, 232, 255],
                    [170, 160, 130, 255],
                    [89, 232, 236, 255],
                    [208, 247, 180, 255],
                ],
            ),
            (
                0x415850,
                Blend::LinearBurn,
                false,
                256,
                0xb8_005d,
                [
                    [167, 0, 96, 216],
                    [0, 0, 0, 118],
                    [0, 55, 112, 88],
                    [4, 156, 0, 228],
                ],
            ),
            (
                0x4166fc,
                Blend::LinearLight,
                false,
                256,
                0x170_00ba,
                [
                    [255, 156, 255, 255],
                    [40, 32, 2, 235],
                    [0, 144, 255, 175],
                    [72, 255, 67, 255],
                ],
            ),
            (
                0x413b8c,
                Blend::Screen,
                true,
                256,
                sentinel,
                [
                    [240, 178, 220, 255],
                    [147, 132, 70, 255],
                    [84, 224, 213, 255],
                    [206, 245, 176, 255],
                ],
            ),
        ] {
            let source = Pixels::from_fn(4, 1, |x, _| crate::Pixel(src[x as usize]));
            let mut target = Pixels::from_fn(6, 1, |x, _| crate::Pixel(dst[x as usize]));
            let workers = [Cell::new(sentinel)];
            let row = SoftwareBlend {
                version: 555,
                opacity,
                blend,
                source_alpha: marked,
                target_alpha: true,
            };
            let clip = Rect::image(&target);
            let registers = Registers {
                workers: Some(&workers),
                ..Registers::default()
            };
            blit_native_rows(&mut target, &source, (1, 0), clip, row, registers);
            let pixels: Vec<_> = (1..5).map(|x| target.get_pixel(x, 0).0).collect();
            assert_eq!(pixels, drawn, "{entry:#x}");
            assert_eq!(workers[0].get(), mm3, "{entry:#x}");
        }
    }

    // Three pixels from an aligned x=0 with 0x5a5a5a5a in MM3, run under
    // Unicorn as above. The third pixel is past the last pair, and MM3
    // keeps what the second one left.
    #[test]
    fn an_odd_row_leaves_mm3_from_its_last_pair() {
        let dst = [[28, 46, 43, 255], [184, 86, 157, 255], [128, 108, 18, 255]];
        let src = [[238, 163, 194, 216], [84, 90, 120, 118], [12, 90, 166, 88]];
        for (entry, blend, mm3, drawn) in [
            (
                0x415850,
                Blend::LinearBurn,
                0x5a_0078,
                [[11, 0, 0, 216], [13, 0, 22, 118], [0, 0, 0, 88]],
            ),
            (
                0x4166fc,
                Blend::LinearLight,
                0xb4_00f0,
                [[248, 116, 175, 255], [96, 10, 141, 235], [0, 32, 94, 175]],
            ),
            (
                0x413b58,
                Blend::Screen,
                0x92_00cb,
                [
                    [240, 180, 205, 255],
                    [207, 146, 203, 255],
                    [134, 160, 173, 255],
                ],
            ),
        ] {
            let source = Pixels::from_fn(3, 1, |x, _| crate::Pixel(src[x as usize]));
            let mut target = Pixels::from_fn(3, 1, |x, _| crate::Pixel(dst[x as usize]));
            let workers = [Cell::new(0x5a5a_5a5a)];
            let row = SoftwareBlend {
                version: 555,
                opacity: 256,
                blend,
                source_alpha: false,
                target_alpha: true,
            };
            let clip = Rect::image(&target);
            let registers = Registers {
                workers: Some(&workers),
                ..Registers::default()
            };
            blit_native_rows(&mut target, &source, (0, 0), clip, row, registers);
            let pixels: Vec<_> = target.pixels().map(|pixel| pixel.0).collect();
            assert_eq!(pixels, drawn, "{entry:#x}");
            assert_eq!(workers[0].get(), mm3, "{entry:#x}");
        }
    }

    #[test]
    fn screen_has_a_packed_full_row_and_distinct_rgba_and_rgb_scalar_rows() {
        let src = [83, 85, 237, 64];
        let dst = [177, 192, 17, 191];
        for version in [290, 481, 500, 555] {
            let pair = if version == 500 {
                [203, 214, 239, 208]
            } else {
                [202, 213, 239, 207]
            };
            assert_eq!(
                pixels(3, src, dst, version, Blend::Screen, 256, false),
                [pair, pair, [203, 213, 239, 208]]
            );
            assert_eq!(
                pixels(1, src, dst, version, Blend::Screen, 173, false),
                [[194, 206, 167, 202]]
            );
            assert_eq!(
                pixels(1, src, dst, version, Blend::Screen, 256, true),
                [[183, 197, 73, 191]]
            );
            assert_eq!(
                pixels(1, src, dst, version, Blend::Screen, 173, true),
                [[181, 195, 54, 191]]
            );
        }
    }

    #[test]
    fn difference_rounds_by_the_source_plane_and_blends_unmarked_alpha() {
        for version in [290, 481, 500, 555] {
            let src = [91, 91, 91, 255];
            let dst = [177, 177, 177, 47];
            assert_eq!(
                pixels(1, src, dst, version, Blend::Difference, 128, false),
                [[132, 132, 132, 127]]
            );
            assert_eq!(
                pixels(1, src, dst, version, Blend::Difference, 128, true),
                [[131, 131, 131, 47]]
            );
            assert_eq!(
                pixels(1, src, dst, version, Blend::Difference, 511, true),
                [[86, 86, 86, 47]]
            );
        }
    }

    #[test]
    fn an_unmarked_display_target_does_not_expose_the_raw_alpha_lane() {
        let source = surface(2, 1, [91, 91, 91, 91]).unwrap();
        let mut target = surface(2, 1, [177, 177, 177, 0]).unwrap();
        blit_native(
            &mut target,
            &source,
            (0, 0),
            Rect::new(0, 0, 1, 1),
            SoftwareBlend {
                version: 481,
                opacity: 128,
                blend: Blend::Difference,
                source_alpha: false,
                target_alpha: false,
            },
        );
        assert_eq!(target.get_pixel(0, 0).0, [132, 132, 132, 255]);
        assert_eq!(target.get_pixel(1, 0).0, [177, 177, 177, 0]);
    }

    #[test]
    fn merge_selects_each_opacity_row_and_reads_alpha_bytes_despite_source_flag() {
        let source = Bitmap::with_native_alpha(surface(1, 1, [199, 57, 117, 95]).unwrap(), false);
        for version in [290, 481, 500, 555] {
            let partial = if matches!(version, 481 | 555) {
                [104, 95, 190, 147]
            } else {
                [104, 94, 189, 148]
            };
            for (src, dst, expected) in [
                (256, None, [108, 93, 187, 209]),
                (173, None, [86, 101, 203, 199]),
                (256, Some(159), [127, 85, 172, 166]),
                (173, Some(159), partial),
            ] {
                let old = [33, 123, 245, 181];
                let mut target = Bitmap::with_native_alpha(surface(3, 1, old).unwrap(), false);
                merge_native(
                    &mut target,
                    &source,
                    (1, 0),
                    src,
                    dst,
                    version,
                    Blend::Lighten,
                )
                .unwrap();
                assert_eq!(target.pixel((0, 0)), Some(old));
                assert_eq!(target.pixel((1, 0)), Some(expected));
                assert_eq!(target.pixel((2, 0)), Some(old));
                assert!(target.has_alpha());
            }
        }
    }

    #[test]
    fn four_leaf_normal_uses_four_bgr_bytes_and_complements_partial_alpha() {
        assert_eq!(
            pixels(
                2,
                [40, 142, 108, 255],
                [201, 43, 137, 181],
                247,
                Blend::Normal,
                128,
                false,
            ),
            [[121, 93, 123, 181], [120, 92, 123, 181]]
        );
        let src = [199, 57, 117, 95];
        let dst = [33, 123, 245, 181];
        assert_eq!(
            pixels(2, src, dst, 247, Blend::Normal, 173, true),
            [[74, 106, 212, 181], [53, 115, 212, 181]]
        );
        assert_eq!(
            pixels(1, src, dst, 247, Blend::Normal, 173, true),
            [[75, 105, 212, 181]]
        );
        let src = [91, 91, 91, 255];
        let dst = [177, 177, 177, 47];
        assert_eq!(
            pixels(1, src, dst, 247, Blend::Difference, 256, true),
            [[87, 87, 87, 47]]
        );
        assert_eq!(
            pixels(1, src, dst, 247, Blend::Difference, 128, true),
            [[132, 132, 132, 47]]
        );
    }

    #[test]
    fn four_leaf_mid_reads_each_inverse_color_at_the_clipped_source_position() {
        let old = [201, 43, 137, 181];
        let mut target = surface(2, 1, old).unwrap();
        let source = Bitmap::solid(2, 1, [40, 142, 108, 0]).unwrap();
        let mut mask = surface(2, 1, [255, 255, 255, 255]).unwrap();
        mask.get_pixel_mut(1, 0).0 = [17, 121, 239, 0];
        let row = SoftwareBlend {
            version: 247,
            opacity: 173,
            blend: Blend::Normal,
            source_alpha: false,
            target_alpha: true,
        };
        assert!(blit_four_leaf(
            &mut target,
            &source,
            Some(&mask.into()),
            (-1, 0),
            Rect::new(0, 0, 1, 1),
            row,
            Registers::default(),
        ));
        assert_eq!(target.get_pixel(0, 0).0, [99, 78, 136, 181]);
        assert_eq!(target.get_pixel(1, 0).0, old);

        let wrong_size = Bitmap::solid(1, 1, [17, 121, 239, 0]).unwrap();
        assert!(!blit_four_leaf(
            &mut target,
            &source,
            Some(&wrong_size),
            (0, 0),
            Rect::new(0, 0, 2, 1),
            row,
            Registers::default(),
        ));
        assert_eq!(target.get_pixel(0, 0).0, [99, 78, 136, 181]);
        assert_eq!(target.get_pixel(1, 0).0, old);
    }

    #[test]
    fn legacy_merge_uses_mode_only_when_the_destination_has_no_alpha_plane() {
        let old = [33, 123, 245, 181];
        for (src_marked, dst_marked, layer_a, expected) in [
            (true, true, 256, [108, 94, 188, 209]),
            (true, true, 173, [85, 103, 205, 199]),
            (false, true, 173, [155, 75, 151, 231]),
            (false, false, 173, [167, 161, 251, 255]),
        ] {
            let source =
                Bitmap::with_native_alpha(surface(1, 1, [199, 57, 117, 95]).unwrap(), src_marked);
            let mut target = Bitmap::with_native_alpha(surface(1, 1, old).unwrap(), dst_marked);
            merge_native(&mut target, &source, (0, 0), layer_a, None, 247, Blend::Add).unwrap();
            assert_eq!(target.pixel((0, 0)), Some(expected));
            assert_eq!(target.has_alpha(), dst_marked);
        }
    }

    #[test]
    fn merge2_still_scales_destination_alpha_when_source_layer_opacity_is_zero() {
        let source = Bitmap::solid(1, 1, [199, 57, 117, 251]).unwrap();
        let old = [33, 123, 245, 244];
        for version in [290, 481, 500, 555] {
            let mut target = Bitmap::with_native_alpha(surface(2, 1, old).unwrap(), false);
            merge_native(
                &mut target,
                &source,
                (0, 0),
                0,
                None,
                version,
                Blend::Normal,
            )
            .unwrap();
            assert!(!target.has_alpha());
            assert_eq!(target.pixel((0, 0)), Some(old));

            merge_native(
                &mut target,
                &source,
                (0, 0),
                0,
                Some(173),
                version,
                Blend::Normal,
            )
            .unwrap();
            assert_eq!(target.pixel((0, 0)), Some([33, 123, 245, 164]));
            assert!(target.has_alpha());

            merge_native(
                &mut target,
                &source,
                (1, 0),
                256,
                None,
                version,
                Blend::Normal,
            )
            .unwrap();
            assert_eq!(target.pixel((1, 0)), Some([195, 58, 119, 255]));
        }
    }
}
