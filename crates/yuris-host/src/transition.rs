use std::io;

use crate::composite::{Rows, paint};
use crate::texture::{TextureInput, TextureSample, TextureTiles};
use crate::{Bitmap, Blend, Layer, Pixel, Pixels, Rect, TextureDevice};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Transition {
    pub mask: Option<(String, i64)>,
    pub progress: u16,
    pub precision: i16,
    pub texture: TextureFade,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TextureFade {
    pub enabled: bool,
    pub target: Option<(String, i64)>,
    pub progress: u16,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            mask: None,
            progress: 256,
            precision: 0,
            texture: TextureFade::default(),
        }
    }
}

impl Transition {
    pub(crate) fn hidden(&self) -> bool {
        !self.texture.enabled && self.mask.is_some() && self.progress == 0
    }
}

/// CGACT selects one of two bitmap operations by keyword.
pub enum BitmapFade<'a> {
    Crossfade(i16),
    Masked {
        mask: &'a Bitmap,
        level: u8,
        precision: i32,
    },
}

impl Bitmap {
    /// CG MID copies the mask at command time, including when it is hidden.
    pub fn replace_alpha(&mut self, mask: &Self) -> io::Result<()> {
        same_size(self, mask, "CG MID")?;
        for (x, y, target) in self.pixels_mut()?.enumerate_pixels_mut() {
            target[3] = mask.pixel((i64::from(x), i64::from(y))).unwrap()[2];
        }
        self.mark_alpha();
        Ok(())
    }

    /// Composes the source bitmaps into the existing destination at X/Y.
    /// Pixels outside the clipped destination rectangle keep their value.
    /// Returns whether every pixel read lies inside its bitmap.
    pub fn apply_fade(
        &mut self,
        first: &Self,
        second: &Self,
        origin: (i64, i64),
        fade: BitmapFade<'_>,
    ) -> io::Result<bool> {
        let (width, height) = first.size();
        let (target_width, target_height) = self.size();
        let area = Rect::new(origin.0, origin.1, width, height).intersect(Rect::new(
            0,
            0,
            target_width,
            target_height,
        ));
        if area.left >= area.right || area.top >= area.bottom {
            return Ok(true);
        }
        let mix = match fade {
            BitmapFade::Crossfade(level) => Mix::Even(i32::from(level.clamp(-1, 255)) + 1),
            BitmapFade::Masked { level: 0, .. } => Mix::First,
            BitmapFade::Masked { level: 255, .. } => Mix::Second,
            BitmapFade::Masked {
                mask,
                level,
                precision,
            } => Mix::Masked(mask, Box::new(table(256 - i32::from(level), precision))),
        };
        // The row routine takes eight bytes at a time. At the midpoint its SSE
        // build averages them with PAVGB, which rounds up.
        let paired = area.right - (area.right - area.left) % 2;
        let mut covered = true;
        let target = self.pixels_mut()?;
        for y in area.top..area.bottom {
            for x in area.left..area.right {
                let point = (x - origin.0, y - origin.1);
                let a = first.pixel(point).unwrap();
                let b = linear(second, point);
                let result = match &mix {
                    Mix::First => Some(a),
                    Mix::Second => b,
                    Mix::Even(128) if x < paired => b.map(|b| average(a, b)),
                    Mix::Even(weight) => b.map(|b| interpolate(a, b, *weight)),
                    Mix::Masked(mask, weights) => {
                        b.zip(linear(mask, point)).map(|(b, [_, _, blue, _])| {
                            match weights[usize::from(blue)] {
                                ..=1 => b,
                                weight => retreat(b, a, weight),
                            }
                        })
                    }
                };
                match result {
                    Some(pixel) => target.put_pixel(x as u32, y as u32, Pixel(pixel)),
                    None => covered = false,
                }
            }
        }
        self.mark_alpha();
        Ok(covered)
    }
}

enum Mix<'a> {
    First,
    Second,
    Even(i32),
    Masked(&'a Bitmap, Box<[i32; 256]>),
}

fn interpolate(from: [u8; 4], to: [u8; 4], weight: i32) -> [u8; 4] {
    std::array::from_fn(|i| {
        let start = i32::from(from[i]);
        (start + (((i32::from(to[i]) - start) * weight) >> 8)) as u8
    })
}

// TRANSITION2 subtracts the shifted difference, so it rounds the other way.
fn retreat(from: [u8; 4], to: [u8; 4], weight: i32) -> [u8; 4] {
    std::array::from_fn(|i| {
        let start = i32::from(from[i]);
        (start - (((start - i32::from(to[i])) * weight) >> 8)) as u8
    })
}

fn average(a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
    std::array::from_fn(|i| ((u16::from(a[i]) + u16::from(b[i]) + 1) >> 1) as u8)
}

// The engine finds a row from the bitmap's own width and reads on from there,
// so a narrow bitmap continues into its next row.
fn linear(bitmap: &Bitmap, (x, y): (i64, i64)) -> Option<[u8; 4]> {
    let (width, _) = bitmap.size();
    let index = y.checked_mul(width)?.checked_add(x)?;
    bitmap.pixel((index.checked_rem(width)?, index / width))
}

pub(crate) fn draw_transition(
    layer: &Layer,
    source: &Bitmap,
    mask: &Bitmap,
    (version, byte_masks, dib_mask): (u32, bool, Option<&Bitmap>),
    out: &mut Pixels,
    origin: (i64, i64),
    clip: Rect,
) -> io::Result<()> {
    same_size(source, mask, "CG TID")?;
    if let Some(alpha) = dib_mask {
        same_size(source, alpha, "CG MID")?;
    }
    let (width, height) = source.size();
    let bounds = Rect::new(origin.0, origin.1, width, height).intersect(clip);
    if bounds.left >= bounds.right || bounds.top >= bounds.bottom {
        return Ok(());
    }
    let opacity = layer.opacity.min(256);
    let weights = table(
        layer.transition.progress.into(),
        layer.transition.precision.into(),
    )
    .map(|weight| (weight * i32::from(opacity)) >> 8);
    let transparent = (!byte_masks || layer.dib_mask.enabled) && source.has_alpha();
    if version != 0 && !byte_masks {
        draw_bgra_transition(
            layer,
            source,
            mask,
            out,
            origin,
            bounds,
            (version, &weights),
        );
        return Ok(());
    }
    for y in bounds.top..bounds.bottom {
        for x in bounds.left..bounds.right {
            let point = (x - origin.0, y - origin.1);
            let src = source.pixel(point).unwrap();
            let level = mask.pixel(point).unwrap();
            let dst = out.get_pixel_mut(x as u32, y as u32);
            // The 247 row functions write RGB into a 24-bit destination.
            if byte_masks {
                let alpha = dib_mask
                    .and_then(|mask| mask.pixel(point))
                    .map(|pixel| [255 - pixel[0], 255 - pixel[1], 255 - pixel[2]])
                    .or(transparent.then_some([src[3]; 3]));
                if alpha.is_none() && layer.blend == Blend::Normal {
                    let offset = 3 * (x - bounds.left);
                    let row = 3 * (bounds.right - bounds.left);
                    blend_bytes(layer, &mut dst.0, src, level, offset, row - row % 4);
                } else {
                    blend_247_pixel(layer, dst, src, level[2], alpha);
                }
                continue;
            }
            let weight = weights[usize::from(level[2])];
            if weight <= 1 {
                continue;
            }
            if dst[3] == 255 && layer.blend == Blend::Normal {
                let coverage = weight * if transparent { i32::from(src[3]) } else { 256 };
                for i in 0..3 {
                    let difference = i32::from(src[i]) - i32::from(dst[i]);
                    dst[i] = (i32::from(dst[i]) + ((difference * coverage) >> 16)) as u8;
                }
            } else {
                paint(dst, Pixel(src), weight as u16, layer.blend);
            }
        }
    }
    Ok(())
}

fn draw_bgra_transition(
    layer: &Layer,
    source: &Bitmap,
    mask: &Bitmap,
    out: &mut Pixels,
    origin: (i64, i64),
    bounds: Rect,
    (version, weights): (u32, &[i32; 256]),
) {
    let marked = source.has_alpha();
    let t = i32::from(layer.transition.progress);
    let ta = i32::from(layer.transition.precision);
    let packed = !marked && layer.blend == Blend::Normal && layer.opacity >= 256 && ta != 256;
    let factor = broadcast_words(ta >> 1);
    let bias = broadcast_words((ta >> 1) * t + t - (ta << 7));
    // Each channel's weight for a mask byte in the packed loop.
    let pair_weights: [[i32; 256]; 2] = std::array::from_fn(|word| {
        std::array::from_fn(|level| {
            let weight = (level as i16)
                .wrapping_mul(factor[word])
                .wrapping_add(bias[word])
                .clamp(0, 255);
            i32::from(weight) + 1
        })
    });
    let columns = bounds.left - origin.0..bounds.right - origin.0;
    let width = (columns.end - columns.start) as usize;
    let pair_end = if packed { width - width % 2 } else { 0 };
    let (sources, masks) = (rows(source, width), rows(mask, width));
    let stride = out.width() as usize;
    let mut prior = [0; 4];
    for index in 0..bounds.bottom - bounds.top {
        let y = if version == 290 {
            bounds.bottom - 1 - index
        } else {
            bounds.top + index
        };
        let source = sources.row(y - origin.1, columns.clone());
        let mask = masks.row(y - origin.1, columns.clone());
        let start = y as usize * stride + bounds.left as usize;
        let target = &mut out.as_chunks_mut::<4>().0[start..start + width];
        let (paired, rest) = target.split_at_mut(pair_end);
        for (x, ((dst, src), level)) in paired.iter_mut().zip(source).zip(mask).enumerate() {
            let first_pixel = x % 2 == 0;
            for i in 0..4 {
                let before = i32::from(dst[i]);
                let from = i32::from(src[i]);
                let weight = pair_weights[i % 2][usize::from(level[i])];
                let low = if first_pixel { i32::from(prior[i]) } else { 0 };
                let source = (((from << 8) + low) * weight) >> 16;
                dst[i] = (before + source - ((before * weight) >> 8)).clamp(0, 255) as u8;
            }
            if first_pixel {
                // The low bytes of MM1 survive into the next pair.
                prior = *dst;
            }
        }
        let rest = rest
            .iter_mut()
            .zip(&source[pair_end..])
            .zip(&mask[pair_end..]);
        for ((dst, src), level) in rest {
            if packed {
                for i in 0..4 {
                    let weight = weights[usize::from(level[i])];
                    if weight > 1 {
                        let before = i32::from(dst[i]);
                        dst[i] = (before - (((before - i32::from(src[i])) * weight) >> 8)) as u8;
                    }
                }
                continue;
            }
            let weight = weights[usize::from(level[2])];
            if weight <= 1 {
                continue;
            }
            let alpha = if marked {
                i32::from(src[3]) + i32::from(layer.blend != Blend::Normal)
            } else {
                256
            };
            // A clear Normal pixel changes nothing.
            if alpha == 0 {
                continue;
            }
            for (i, d) in dst[..3].iter_mut().enumerate() {
                let blended = layer.blend.channel(u32::from(src[i]), u32::from(*d)) as i32;
                let current = i32::from(*d);
                *d = (current + (((blended - current) * alpha * weight) >> 16)) as u8;
            }
        }
    }
}

fn rows(bitmap: &Bitmap, width: usize) -> Rows<'_> {
    match bitmap {
        Bitmap::Image { pixels, .. } => Rows::of(pixels),
        Bitmap::Solid { color, .. } => Rows::solid(*color, width),
    }
}

fn broadcast_words(value: i32) -> [i16; 2] {
    // The original adds the input to its shifted value, carrying into the
    // upper word for negative inputs. Green and alpha take that upper word.
    let bits = ((value as u32) << 16).wrapping_add(value as u32);
    [bits as i16, (bits >> 16) as i16]
}

fn blend_247_pixel(
    layer: &Layer,
    dst: &mut Pixel<u8>,
    src: [u8; 4],
    mask_blue: u8,
    alpha: Option<[u8; 3]>,
) {
    let blend = layer.blend;
    let opacity = i32::from(layer.opacity);
    let t = i32::from(layer.transition.progress);
    let ta = i32::from(layer.transition.precision);
    let base = (ta >> 1) * t + t - 128 * ta;
    let weight = ((i32::from(mask_blue) * ta) >> 1) + base;
    if weight <= 1 {
        return;
    }
    // Four-leaf's full-opacity Normal alpha table has 256 columns.
    let limit = if blend == Blend::Normal && opacity == 256 {
        255
    } else {
        256
    };
    let weight = weight.min(limit);

    let (alpha, coverage) = alpha.map_or((256, weight), |alpha| {
        let alpha = i32::from(alpha[2]);
        (alpha, (weight * (alpha + 1)) >> 8)
    });
    for (target, source) in dst.0[..3].iter_mut().zip(src) {
        let fade = |delta: i32| {
            let delta = (delta * opacity) >> 8;
            (delta * coverage) >> 8
        };
        let table_delta = |delta: i32| {
            let delta = (delta * alpha) >> 8;
            let masked = delta * weight;
            match blend {
                // Difference reads the signed division table for its last step.
                Blend::Difference if opacity == 256 => masked / 256,
                Blend::Difference => ((masked >> 8) * opacity) / 256,
                _ => ((masked >> 8) * opacity) >> 8,
            }
        };
        let d = i32::from(*target);
        let s = i32::from(source);
        *target = match blend {
            Blend::Normal => d - fade(d - s),
            Blend::Multiply => d - fade(d - s * d / 255),
            Blend::Screen => d + fade(s - s * d / 255),
            _ => d + table_delta(blend.channel(s as u32, d as u32) as i32 - d),
        } as u8;
    }
}

// 247 walks the row as plain B, G, R bytes. At A=256 its MMX loop takes four
// bytes at a time, up to `grouped`, and the byte loop takes the others.
fn blend_bytes(
    layer: &Layer,
    dst: &mut [u8; 4],
    src: [u8; 4],
    mask: [u8; 4],
    offset: i64,
    grouped: i64,
) {
    let t = i32::from(layer.transition.progress);
    let ta = i32::from(layer.transition.precision);
    let base = (ta >> 1) * t + t - 128 * ta;
    let factors = broadcast_words(ta / 2);
    let base_words = broadcast_words(base);
    for (byte, i) in (offset..).zip([2, 1, 0]) {
        let (d, s) = (i32::from(dst[i]), i32::from(src[i]));
        if layer.opacity == 256 && byte < grouped {
            let lane = (byte % 2) as usize;
            let level = i16::from(mask[i])
                .wrapping_mul(factors[lane])
                .wrapping_add(base_words[lane]);
            let weight = i32::from(level.clamp(0, 255)) + 1;
            dst[i] = (d + ((s * weight) >> 8) - ((d * weight) >> 8)) as u8;
            continue;
        }
        let channel = if layer.opacity == 256 { i } else { 2 };
        let weight = ((i32::from(mask[channel]) * ta) >> 1) + base;
        if weight <= 1 {
            continue;
        }
        let step = if layer.opacity == 256 {
            d - s
        } else {
            (d - s) * i32::from(layer.opacity) / 256
        };
        dst[i] = (d - ((step * weight.min(256)) >> 8)) as u8;
    }
}

/// Evaluates the two texture pixel shaders using the same UV for both samplers.
/// The Win32 presenter still blits the software scene.
pub(crate) fn draw_texture(
    layer: &Layer,
    source: &Bitmap,
    (mask, other): (Option<TextureInput<'_>>, Option<TextureInput<'_>>),
    out: &mut Pixels,
    origin: (i64, i64),
    clip: Rect,
    (version, readback, device): (u32, bool, &TextureDevice),
) -> io::Result<()> {
    let (width, height) = source.size();
    let bounds = Rect::new(origin.0, origin.1, width, height).intersect(clip);
    let progress = i32::from(layer.transition.progress);
    let precision = i32::from(layer.transition.precision);
    let fade = u32::from(layer.transition.texture.progress);
    // sat(T * (TA + 2) / 512 - (red / 255) * TA / 2).
    const MASK_DENOMINATOR: i32 = 512 * 255;
    let ramp = progress * (precision + 2) * 255;
    let shade = |mut color: [u8; 4], red: Option<u8>, second: Option<[u8; 4]>| {
        if let Some(red) = red {
            let red = i32::from(red);
            let weight = (ramp - red * precision * 256).clamp(0, MASK_DENOMINATOR);
            let scaled = i64::from(color[3]) * i64::from(weight) * i64::from(layer.opacity);
            let denominator = i64::from(MASK_DENOMINATOR) * 256;
            color[3] = ((scaled + denominator / 2) / denominator) as u8;
        } else if let Some(second) = second {
            let alpha = u32::from(color[3]) * (256 - fade) + u32::from(second[3]) * fade;
            color[3] = ((alpha * u32::from(layer.opacity) + 32768) >> 16) as u8;
            for (channel, next) in color[..3].iter_mut().zip(second) {
                *channel = ((u32::from(*channel) * (256 - fade) + u32::from(next) * fade + 128)
                    >> 8) as u8;
            }
        }
        color
    };
    if layer.texture.is_some() {
        // The mask takes precedence. A fade can also draw an opaque piece
        // of its other texture inside the source tile's transparent padding.
        let padded = mask.is_none()
            && other.is_some_and(|input| input.bitmap().map(Bitmap::size) != Some(source.size()));
        let other = other.filter(|_| mask.is_none()).map(TextureInput::tiles);
        let mask = mask.map(TextureInput::tiles);
        let draw = crate::TextureDraw {
            version,
            mode: layer.texture_mode,
            transform: layer.transform,
            origin: (
                origin.0.saturating_sub(layer.position.0),
                origin.1.saturating_sub(layer.position.1),
            ),
            clip,
            opacity: layer.opacity,
            blend: layer.blend,
        };
        let shade_sample = |sample: TextureSample, color| {
            let texel = |tiles: &Option<TextureTiles<'_>>| {
                tiles
                    .as_ref()
                    .map_or(TextureTiles::UNBOUND, |tiles| tiles.read(sample))
            };
            shade(
                color,
                mask.as_ref().map(|mask| texel(mask)[0]),
                other.as_ref().map(texel),
            )
        };
        draw.draw_shaded_on(out, source, device, (padded, readback), shade_sample);
        return Ok(());
    }
    let mask = mask.and_then(TextureInput::bitmap);
    let other = other.and_then(TextureInput::bitmap);
    if let Some(mask) = mask {
        same_size(source, mask, "textured CG TID")?;
    }
    if let Some(other) = other {
        same_size(source, other, "textured CG FID")?;
    }
    for y in bounds.top..bounds.bottom {
        for x in bounds.left..bounds.right {
            let point = (x - origin.0, y - origin.1);
            let color = shade(
                source.pixel(point).unwrap(),
                mask.and_then(|bitmap| bitmap.pixel(point))
                    .map(|pixel| pixel[0]),
                other.and_then(|bitmap| bitmap.pixel(point)),
            );
            paint(
                out.get_pixel_mut(x as u32, y as u32),
                Pixel(color),
                256,
                layer.blend,
            );
        }
    }
    Ok(())
}

fn same_size(a: &Bitmap, b: &Bitmap, operation: &str) -> io::Result<()> {
    if a.size() == b.size() {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "{operation} needs equal bitmap dimensions, got {:?} and {:?}",
            a.size(),
            b.size()
        ),
    ))
}

fn table(t: i32, ta: i32) -> [i32; 256] {
    std::array::from_fn(|blue| {
        let blue = blue as i32;
        if ta == 256 {
            if blue >= 256 - t { 256 } else { 0 }
        } else {
            (blue.wrapping_mul(ta) >> 1)
                .wrapping_add((ta >> 1).wrapping_mul(t))
                .wrapping_sub(ta.wrapping_mul(128))
                .wrapping_add(t)
                .clamp(-1, 255)
                + 1
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Scene, surface};

    fn test_mask() -> Bitmap {
        let mut mask = surface(4, 1, [207, 0, 0, 34]).unwrap();
        for (pixel, value) in mask.pixels_mut().zip([124, 125, 128, 132]) {
            pixel[2] = value;
        }
        mask.into()
    }

    /// The hash of random transitions, from the loop that read each pixel
    /// through its bitmap.
    #[test]
    fn native_transitions_keep_their_pixels() {
        let mut seed = 0x2545_f491u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for case in 0..3000u32 {
            let (width, height) = (1 + next() % 19, 1 + next() % 5);
            let mut image = |alphas: &[u8]| {
                Pixels::from_fn(width, height, |_, _| {
                    let [r, g, b, _] = next().to_le_bytes();
                    Pixel([r, g, b, alphas[next() as usize % alphas.len()]])
                })
            };
            let source = image(&[0, 255, 0, 17, 201]);
            let mask = image(&[0, 60, 128, 255]);
            let mut out = image(&[255]);
            let marked = case % 3 == 0;
            let source = if case % 11 == 0 {
                Bitmap::solid(width.into(), height.into(), [40, 90, 200, 77]).unwrap()
            } else {
                Bitmap::with_native_alpha(source, marked)
            };
            let mut layer = Layer::default();
            layer.opacity = [256, 256, 90][next() as usize % 3];
            layer.blend =
                [Blend::Normal, Blend::Normal, Blend::Add, Blend::Multiply][next() as usize % 4];
            layer.transition.progress = (next() % 257) as _;
            layer.transition.precision = [256, 2, 16, 64, 255][next() as usize % 5];
            let origin = (i64::from(next() % 7) - 3, i64::from(next() % 3) - 1);
            let clip = Rect::image(&out);
            let version = [290, 481, 500, 555][next() as usize % 4];
            let version = (version, false, None);
            let mask = Bitmap::with_native_alpha(mask, true);
            draw_transition(&layer, &source, &mask, version, &mut out, origin, clip).unwrap();
            for &byte in out.as_raw() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
            }
        }
        assert_eq!(hash, 0xa1ad_0ce2_115b_e83d);
    }

    #[test]
    fn differently_sized_texture_mask_uses_the_normalized_tile_coordinate() {
        let source = Bitmap::solid(1, 5, [111, 177, 231, 255]).unwrap();
        let mask = Bitmap::from(Pixels::from_fn(1, 21, |_, y| {
            Pixel([
                match y {
                    3 => 64,
                    4 => 192,
                    _ => 0,
                },
                17,
                241,
                255,
            ])
        }));
        let mut scene = Scene::default();
        let layer = scene.get_mut("image", 0, true).unwrap().unwrap();
        layer.texture = Some(crate::Texture::upload(&source));
        layer.transform.position = (50, 50);
        layer.transition.progress = 128;
        layer.transition.precision = 2;
        let mut output = surface(1, 9, [0; 4]).unwrap();
        draw_texture(
            layer,
            &source,
            (Some(TextureInput::Bitmap(&mask)), None),
            &mut output,
            (0, 0),
            Rect::new(0, 0, 1, 9),
            (555, false, &TextureDevice::default()),
        )
        .unwrap();
        // y=2 supplies v=2/16 from the source tile. In the mask's 32-high
        // tile that samples rows 3 and 4 evenly, giving red 128. TA=2 and
        // T=128 give fragment alpha 127. The framebuffer weights all four
        // fragment channels by 127/255 over transparent black.
        assert_eq!(output.get_pixel(0, 2).0, [55, 88, 115, 63]);
    }

    #[test]
    fn differently_sized_texture_fade_can_draw_in_the_source_tile_padding() {
        let source = Bitmap::solid(1, 5, [111, 177, 231, 255]).unwrap();
        let other = Bitmap::from(Pixels::from_fn(1, 21, |_, y| {
            Pixel(match y {
                13 => [59, 47, 197, 255],
                14 => [193, 101, 221, 255],
                _ => [0; 4],
            })
        }));
        let mut scene = Scene::default();
        let layer = scene.get_mut("image", 0, true).unwrap().unwrap();
        layer.texture = Some(crate::Texture::upload(&source));
        layer.transform.position = (50, 50);
        layer.transition.texture.progress = 128;
        let mut output = surface(1, 9, [0; 4]).unwrap();
        draw_texture(
            layer,
            &source,
            (None, Some(TextureInput::Bitmap(&other))),
            &mut output,
            (0, 0),
            Rect::new(0, 0, 1, 9),
            (555, false, &TextureDevice::default()),
        )
        .unwrap();
        // The 16-high source tile has transparent padding here. y=7 supplies
        // v=7/16 for both samplers, picking rows 13 and 14 evenly in the other
        // 32-high tile. F=128 halves that interpolated RGBA. The framebuffer
        // weights those four channels by 128/255 over transparent black.
        assert_eq!(output.get_pixel(0, 7).0, [32, 19, 53, 64]);
    }

    #[test]
    fn fade_uses_unbound_shader_sample_for_absent_secondary_tile() {
        let source = Bitmap::solid(530, 1, [180, 100, 60, 255]).unwrap();
        let other = Bitmap::solid(16, 1, [220, 139, 88, 255]).unwrap();
        let mut scene = Scene::default();
        let layer = scene.get_mut("image", 0, true).unwrap().unwrap();
        layer.texture = Some(crate::Texture::upload(&source));
        layer.transform.position = (50, 50);
        layer.transition.texture.progress = 128;
        let mut output = surface(514, 1, [0; 4]).unwrap();
        draw_texture(
            layer,
            &source,
            (None, Some(TextureInput::Bitmap(&other))),
            &mut output,
            (0, 0),
            Rect::new(0, 0, 514, 1),
            (555, true, &TextureDevice::default()),
        )
        .unwrap();
        // x=513 uses the source's second GPU tile. s1 is unbound at this
        // flat tile index, so F=128 averages in opaque black.
        assert_eq!(output.get_pixel(513, 0).0, [90, 50, 30, 255]);

        draw_texture(
            layer,
            &source,
            (None, Some(TextureInput::Unbound)),
            &mut output,
            (0, 0),
            Rect::new(0, 0, 514, 1),
            (555, true, &TextureDevice::default()),
        )
        .unwrap();
        assert_eq!(output.get_pixel(1, 0).0, [90, 50, 30, 255]);
    }

    #[test]
    fn texture_mask_uses_shader_red_ramp_and_texture_fade_blends_rgba() {
        let mut scene = Scene::default();
        let mask = scene.get_mut("mask", 0, true).unwrap().unwrap();
        mask.bitmap = Some(Bitmap::solid(1, 1, [128, 0, 255, 15]).unwrap());
        mask.visible = false;
        let other = scene.get_mut("other", 0, true).unwrap().unwrap();
        other.bitmap = Some(Bitmap::solid(1, 1, [40, 100, 156, 184]).unwrap());
        other.visible = false;
        let image = scene.get_mut("image", 0, true).unwrap().unwrap();
        image.bitmap = Some(Bitmap::solid(1, 1, [200, 60, 100, 200]).unwrap());
        image.opacity = 128;
        image.transition = Transition {
            mask: Some(("mask".to_owned(), 0)),
            progress: 128,
            precision: 64,
            texture: TextureFade {
                enabled: true,
                target: Some(("other".to_owned(), 0)),
                progress: 128,
            },
        };
        let pixel = |scene: &Scene| scene.frame("", (1, 1), [0; 4]).unwrap().get_pixel(0, 0).0;
        assert_eq!(pixel(&scene), [200, 60, 100, 44]);
        scene
            .get_mut("image", 0, false)
            .unwrap()
            .unwrap()
            .transition
            .progress = 256;
        assert_eq!(pixel(&scene), [200, 60, 100, 100]);
        scene
            .get_mut("image", 0, false)
            .unwrap()
            .unwrap()
            .transition
            .mask = None;
        assert_eq!(pixel(&scene), [120, 80, 128, 96]);
        scene
            .get_mut("image", 0, false)
            .unwrap()
            .unwrap()
            .transition
            .texture
            .progress = 256;
        assert_eq!(pixel(&scene), [40, 100, 156, 92]);
        scene.remove("other", None);
        let image = scene.get_mut("image", 0, false).unwrap().unwrap();
        image.transition.mask = Some(("missing mask".to_owned(), 0));
        image.transition.progress = 0;
        assert_eq!(pixel(&scene), [200, 60, 100, 100]);
    }

    #[test]
    fn cgact_crossfades_all_channels_and_clips_to_the_destination() {
        let first = Bitmap::solid(2, 2, [200, 10, 20, 0]).unwrap();
        let second = Bitmap::solid(2, 2, [1, 80, 120, 255]).unwrap();
        let mut dest = Bitmap::solid(2, 2, [7; 4]).unwrap();
        dest.apply_fade(&first, &second, (-1, 1), BitmapFade::Crossfade(127))
            .unwrap();
        assert_eq!(dest.pixel((0, 1)), Some([100, 45, 70, 127]));
        assert_eq!(dest.pixel((1, 1)), Some([7; 4]));
        assert_eq!(dest.pixel((0, 0)), Some([7; 4]));
        dest.apply_fade(&first, &second, (0, 0), BitmapFade::Crossfade(255))
            .unwrap();
        assert_eq!(dest.pixel((1, 1)), Some([1, 80, 120, 255]));
    }

    #[test]
    fn cgact_crossfade_rounds_up_at_the_midpoint_for_whole_pixel_pairs() {
        let first = Bitmap::solid(3, 2, [0, 1, 4, 254]).unwrap();
        let second = Bitmap::solid(3, 2, [1, 4, 9, 255]).unwrap();
        let mut dest = Bitmap::solid(3, 2, [7; 4]).unwrap();
        let mut fade = |level| {
            dest.apply_fade(&first, &second, (0, 0), BitmapFade::Crossfade(level))
                .unwrap();
            [0, 1, 2].map(|x| dest.pixel((x, 1)).unwrap())
        };
        // SET=127: PAVGB covers pixels 0 and 1, the byte loop the odd one.
        let (pair, odd) = ([1, 3, 7, 255], [0, 2, 6, 254]);
        assert_eq!(fade(127), [pair, pair, odd]);
        // SET=126 and SET=128 floor every pixel.
        assert_eq!(fade(126), [[0, 2, 6, 254]; 3]);
        assert_eq!(fade(128), [[0, 2, 6, 254]; 3]);

        // Pairs count from the left edge of the clipped rectangle.
        let mut shifted = Bitmap::solid(4, 2, [7; 4]).unwrap();
        let fade = BitmapFade::Crossfade(127);
        shifted.apply_fade(&first, &second, (1, 0), fade).unwrap();
        let row = [0, 1, 2, 3].map(|x| shifted.pixel((x, 0)).unwrap());
        assert_eq!(row, [[7; 4], pair, pair, odd]);
    }

    #[test]
    fn cgact_crossfade_reads_each_source_at_its_own_row_stride() {
        let first = Bitmap::solid(2, 2, [0; 4]).unwrap();
        let second = Bitmap::from(Pixels::from_fn(3, 2, |x, y| Pixel([(x + 10 * y) as u8; 4])));
        let mut dest = Bitmap::solid(3, 2, [7; 4]).unwrap();
        dest.apply_fade(&first, &second, (0, 0), BitmapFade::Crossfade(255))
            .unwrap();
        assert_eq!(dest.pixel((1, 1)), Some([11; 4]));
        assert_eq!(dest.pixel((2, 1)), Some([7; 4]));
    }

    #[test]
    fn cgact_sources_continue_into_their_next_row_and_stop_at_their_end() {
        // Rows are found from each bitmap's own width, and no size is checked.
        // A 2x3 source read as 3x2 gives its pixels 0-2 and then 2-4.
        let narrow = Bitmap::from(Pixels::from_fn(2, 3, |x, y| {
            Pixel([(10 * (x + 2 * y)) as u8; 4])
        }));
        let first = Bitmap::solid(3, 2, [0; 4]).unwrap();
        let fades = [
            BitmapFade::Crossfade(255),
            BitmapFade::Masked {
                mask: &first,
                level: 255,
                precision: 0,
            },
        ];
        for fade in fades {
            let mut dest = Bitmap::solid(3, 2, [7; 4]).unwrap();
            assert!(dest.apply_fade(&first, &narrow, (0, 0), fade).unwrap());
            for (index, value) in [0, 10, 20, 20, 30, 40].into_iter().enumerate() {
                let point = (index as i64 % 3, index as i64 / 3);
                assert_eq!(dest.pixel(point), Some([value; 4]), "{point:?}");
            }
        }

        // The mask is found the same way.
        let mask = Bitmap::from(Pixels::from_fn(2, 3, |x, y| {
            Pixel([0, 0, if x + 2 * y == 2 { 255 } else { 0 }, 255])
        }));
        let second = Bitmap::solid(3, 2, [90; 4]).unwrap();
        let mut dest = Bitmap::solid(3, 2, [7; 4]).unwrap();
        let fade = BitmapFade::Masked {
            mask: &mask,
            level: 128,
            precision: 256,
        };
        assert!(dest.apply_fade(&first, &second, (0, 0), fade).unwrap());
        for (index, value) in [90, 90, 0, 0, 90, 90].into_iter().enumerate() {
            let point = (index as i64 % 3, index as i64 / 3);
            assert_eq!(dest.pixel(point), Some([value; 4]), "{point:?}");
        }

        // Past the last pixel there is nothing to read. Those destination
        // pixels stay, and the caller learns about it.
        let short = Bitmap::solid(2, 2, [42; 4]).unwrap();
        let mut dest = Bitmap::solid(3, 2, [7; 4]).unwrap();
        let fade = BitmapFade::Crossfade(255);
        assert!(!dest.apply_fade(&first, &short, (0, 0), fade).unwrap());
        assert_eq!(dest.pixel((0, 1)), Some([42; 4]));
        assert_eq!(dest.pixel((1, 1)), Some([42; 4]));
        assert_eq!(dest.pixel((2, 1)), Some([7; 4]));

        // The endpoints of TRANSITION2 read neither the mask nor the other
        // source.
        let full = Bitmap::solid(3, 2, [42; 4]).unwrap();
        for (level, second, value) in [(0, &short, 0), (255, &full, 42)] {
            let mut dest = Bitmap::solid(3, 2, [7; 4]).unwrap();
            let fade = BitmapFade::Masked {
                mask: &short,
                level,
                precision: 64,
            };
            assert!(dest.apply_fade(&first, second, (0, 0), fade).unwrap());
            assert_eq!(dest.pixel((2, 1)), Some([value; 4]));
        }

        // Only the clipped rectangle counts.
        let mut dest = Bitmap::solid(2, 2, [7; 4]).unwrap();
        let fade = BitmapFade::Crossfade(255);
        assert!(dest.apply_fade(&first, &short, (0, 0), fade).unwrap());
        assert_eq!(dest.pixel((1, 1)), Some([42; 4]));
    }

    #[test]
    fn cgact_masked_transition_uses_a_separate_mask_and_destination() {
        let first = Bitmap::solid(4, 1, [200, 10, 30, 20]).unwrap();
        let second = Bitmap::solid(4, 1, [0, 10, 70, 220]).unwrap();
        let mut dest = Bitmap::solid(4, 1, [0; 4]).unwrap();
        let mask = test_mask();
        dest.apply_fade(
            &first,
            &second,
            (0, 0),
            BitmapFade::Masked {
                mask: &mask,
                level: 128,
                precision: 64,
            },
        )
        .unwrap();
        assert_eq!(dest.pixel((0, 0)), Some([0, 10, 70, 220]));
        assert_eq!(dest.pixel((1, 0)), Some([26, 10, 65, 195]));
        assert_eq!(dest.pixel((2, 0)), Some([101, 10, 50, 120]));
        assert_eq!(dest.pixel((3, 0)), Some([200, 10, 30, 20]));
        dest.apply_fade(
            &first,
            &second,
            (0, 0),
            BitmapFade::Masked {
                mask: &mask,
                level: 0,
                precision: 256,
            },
        )
        .unwrap();
        assert_eq!(dest.pixel((0, 0)), Some([200, 10, 30, 20]));
        dest.apply_fade(
            &first,
            &second,
            (0, 0),
            BitmapFade::Masked {
                mask: &mask,
                level: 255,
                precision: 256,
            },
        )
        .unwrap();
        assert_eq!(dest.pixel((3, 0)), Some([0, 10, 70, 220]));
    }

    #[test]
    fn mid_replaces_alpha_with_blue_and_checks_the_size() {
        let mut src = Bitmap::solid(4, 1, [100, 32, 90, 20]).unwrap();
        let mask = test_mask();
        src.replace_alpha(&mask).unwrap();
        assert_eq!(src.pixel((0, 0)), Some([100, 32, 90, 124]));
        assert_eq!(src.pixel((3, 0)), Some([100, 32, 90, 132]));
        assert!(
            src.replace_alpha(&Bitmap::solid(1, 1, [0; 4]).unwrap())
                .is_err()
        );
    }

    #[test]
    fn transition_uses_live_hidden_mask_and_native_thresholds() {
        let mut scene = Scene::default();
        let layer = scene.get_mut("mask", 2, true).unwrap().unwrap();
        layer.visible = false;
        layer.bitmap = Some(test_mask());
        let layer = scene.get_mut("image", 0, true).unwrap().unwrap();
        layer.bitmap = Some(Bitmap::solid(4, 1, [200, 0, 0, 255]).unwrap());
        layer.transition.mask = Some(("mask".to_owned(), 2));
        layer.transition.progress = 128;
        layer.transition.precision = 64;
        let red = |scene: &Scene| {
            scene
                .frame("", (4, 1), [0, 0, 0, 255])
                .unwrap()
                .pixels()
                .map(|pixel| pixel[0])
                .collect::<Vec<_>>()
        };
        assert_eq!(red(&scene), [0, 25, 100, 200]);
        scene.get_mut("image", 0, false).unwrap().unwrap().opacity = 128;
        assert_eq!(red(&scene), [0, 12, 50, 100]);
        let layer = scene.get_mut("image", 0, false).unwrap().unwrap();
        layer.opacity = 256;
        layer.transition.precision = 256;
        assert_eq!(red(&scene), [0, 0, 200, 200]);
        scene
            .get_mut("image", 0, false)
            .unwrap()
            .unwrap()
            .transition
            .precision = 0;
        assert_eq!(red(&scene), [100, 100, 100, 100]);
        scene.remove("mask", Some(2));
        assert_eq!(red(&scene), [200; 4]);
        scene
            .get_mut("image", 0, false)
            .unwrap()
            .unwrap()
            .transition
            .progress = 0;
        assert_eq!(red(&scene), [0; 4]);
        scene
            .get_mut("image", 0, false)
            .unwrap()
            .unwrap()
            .transition
            .mask = None;
        assert_eq!(red(&scene), [200; 4]);
    }

    #[test]
    fn a_clipped_group_keeps_its_full_mask_size_and_texel_origin() {
        let mut scene = Scene::default();
        let mut mask = surface(2, 1, [0, 0, 0, 255]).unwrap();
        mask.put_pixel(0, 0, Pixel([0, 0, 255, 255]));
        let mask_layer = scene.get_mut("mask", 0, true).unwrap().unwrap();
        mask_layer.visible = false;
        mask_layer.bitmap = Some(mask.into());
        let group = scene.get_mut("group/", 0, true).unwrap().unwrap();
        group.clip = (Some(2), Some(1));
        group.position = (-1, 0);
        group.transition.mask = Some(("mask".to_owned(), 0));
        group.transition.progress = 128;
        group.transition.precision = 256;
        scene
            .get_mut("group/source", 0, true)
            .unwrap()
            .unwrap()
            .bitmap = Some(Bitmap::solid(2, 1, [240, 8, 4, 255]).unwrap());

        let draw = |scene: &Scene| {
            scene
                .frame("", (2, 1), [0, 0, 0, 255])
                .unwrap()
                .get_pixel(0, 0)
                .0
        };
        assert_eq!(draw(&scene), [0, 0, 0, 255]);
        scene.get_mut("group/", 0, false).unwrap().unwrap().position = (0, 0);
        assert_eq!(draw(&scene), [240, 8, 4, 255]);
    }

    #[test]
    fn a_group_fades_to_its_texture_target() {
        let mut scene = Scene::default();
        let target = scene.get_mut("target", 0, true).unwrap().unwrap();
        target.visible = false;
        target.bitmap = Some(Bitmap::solid(1, 1, [0, 200, 0, 255]).unwrap());
        let image = scene.get_mut("group/image", 0, true).unwrap().unwrap();
        image.bitmap = Some(Bitmap::solid(1, 1, [200, 0, 0, 255]).unwrap());
        let group = scene.get_mut("group/", 0, true).unwrap().unwrap();
        group.transition.texture.enabled = true;
        group.transition.texture.target = Some(("target".to_owned(), 0));
        group.transition.texture.progress = 128;
        let draw = |scene: &Scene| {
            let frame = scene.frame("", (1, 1), [0, 0, 0, 255]).unwrap();
            frame.get_pixel(0, 0).0
        };
        assert_eq!(draw(&scene), [100, 100, 0, 255]);

        // At FP=0 the target is not read, so its size is not checked either.
        let target = scene.get_mut("target", 0, false).unwrap().unwrap();
        target.bitmap = Some(Bitmap::solid(2, 1, [0, 200, 0, 255]).unwrap());
        let group = scene.get_mut("group/", 0, false).unwrap().unwrap();
        group.transition.texture.progress = 0;
        let texture = group.transition.texture.clone();
        assert_eq!(draw(&scene), [200, 0, 0, 255]);
        let image = scene.get_mut("group/image", 0, false).unwrap().unwrap();
        image.transition.texture = texture;
        assert_eq!(draw(&scene), [200, 0, 0, 255]);
    }

    #[test]
    fn nested_layer_sets_share_one_scratch_limit() {
        let mut scene = Scene::default();
        let mask = scene.get_mut("mask", 0, true).unwrap().unwrap();
        mask.visible = false;
        mask.bitmap = Some(Bitmap::solid(1, 1, [0; 4]).unwrap());
        let mut add = |name: &str, clip: (i64, i64)| {
            let group = scene.get_mut(name, 0, true).unwrap().unwrap();
            group.clip = (Some(clip.0), Some(clip.1));
            group.transition.mask = Some(("mask".to_owned(), 0));
            group.transition.progress = 1;
            scene.get_mut(&format!("{name}leaf"), 0, true).unwrap();
            let frame = scene.frame("", (8, 8), [0; 4]);
            frame.map(|_| ()).map_err(|error| error.to_string())
        };
        let limit = "nested layer sets exceed 128 MiB of scratch pixels";
        // One set of 64 MiB fits and fails only for its one-pixel mask.
        let alone = add("a/", (4096, 4096)).unwrap_err();
        assert_ne!(alone, limit);
        assert_eq!(add("a/b/", (4096, 4097)).unwrap_err(), limit);
        assert_eq!(add("a/", (8192, 4097)).unwrap_err(), limit);
    }

    #[test]
    fn copying_a_clipped_group_keeps_the_canvas_extent_of_its_children() {
        let mut scene = Scene::default();
        let mask = scene.get_mut("mask", 0, true).unwrap().unwrap();
        mask.visible = false;
        mask.bitmap = Some(test_mask());
        let outer = scene.get_mut("outer/", 0, true).unwrap().unwrap();
        outer.clip = (Some(2), Some(1));
        let inner = scene.get_mut("outer/inner/", 0, true).unwrap().unwrap();
        inner.transition = Transition {
            mask: Some(("mask".to_owned(), 0)),
            progress: 128,
            precision: 256,
            ..Transition::default()
        };
        let image = scene.get_mut("outer/inner/image", 0, true).unwrap();
        image.unwrap().bitmap = Some(Bitmap::solid(4, 1, [200, 10, 0, 255]).unwrap());

        // The unclipped inner group has the canvas extent, 4x1, in both.
        let drawn = scene.frame("", (4, 1), [0, 0, 0, 255]).unwrap();
        let copied = scene.copy_group("outer/", (2, 1), (4, 1)).unwrap();
        assert_eq!(copied.dimensions(), (2, 1));
        assert_eq!(drawn.get_pixel(0, 0).0, [0, 0, 0, 255]);
        assert_eq!(copied.get_pixel(0, 0).0, [0; 4]);
        // Blue is 124 and 125 here, below the threshold of 256 - 128.
        assert_eq!(copied.get_pixel(1, 0).0, [0; 4]);

        let inner = scene.get_mut("outer/inner/", 0, false).unwrap().unwrap();
        inner.position.0 = -2;
        // Moved left, the group shows the mask's bright half: 128 and 132.
        let copied = scene.copy_group("outer/", (2, 1), (4, 1)).unwrap();
        assert_eq!(copied.get_pixel(0, 0).0, [200, 10, 0, 255]);
        assert_eq!(copied.get_pixel(1, 0).0, [200, 10, 0, 255]);
    }

    #[test]
    fn mid_marks_opaque_pixels_for_native_alpha_interpolation() {
        let mut scene = Scene::default();
        let mask = Bitmap::solid(1, 1, [0, 0, 255, 255]).unwrap();
        let mask_layer = scene.get_mut("mask", 0, true).unwrap().unwrap();
        mask_layer.visible = false;
        mask_layer.bitmap = Some(mask.clone());
        let image = scene.get_mut("image", 0, true).unwrap().unwrap();
        let mut bitmap = Bitmap::solid(1, 1, [255; 4]).unwrap();
        bitmap.replace_alpha(&mask).unwrap();
        image.bitmap = Some(bitmap);
        image.transition = Transition {
            mask: Some(("mask".to_owned(), 0)),
            progress: 128,
            precision: 256,
            ..Transition::default()
        };
        let out = scene.frame("", (1, 1), [0, 0, 0, 255]).unwrap();
        assert_eq!(out.get_pixel(0, 0).0, [254, 254, 254, 255]);
    }

    #[test]
    fn a_four_leaf_mask_applies_the_native_step_and_opacity_limits() {
        let mut layer = Layer::default();
        let source = Bitmap::with_native_alpha(surface(1, 1, [211, 181, 191, 255]).unwrap(), true);
        let mask = Bitmap::solid(1, 1, [17, 53, 201, 255]).unwrap();
        let area = Rect::new(0, 0, 1, 1);
        let mut out = surface(1, 1, [1, 71, 73, 137]).unwrap();
        // With TA=0 and T=1, the marked Normal row skips its weight of 1.
        layer.transition.progress = 1;
        layer.transition.precision = 0;
        draw_transition(
            &layer,
            &source,
            &mask,
            (247, true, None),
            &mut out,
            (0, 0),
            area,
        )
        .unwrap();
        assert_eq!(out.get_pixel(0, 0).0, [1, 71, 73, 137]);

        // Multiply uses all 256 weight steps. Only Normal Alpha caps at 255.
        layer.blend = Blend::Multiply;
        layer.transition.progress = 255;
        layer.transition.precision = 2;
        let source = Bitmap::solid(1, 1, [59, 43, 109, 255]).unwrap();
        let mut out = surface(1, 1, [143, 157, 211, 137]).unwrap();
        draw_transition(
            &layer,
            &source,
            &mask,
            (247, true, None),
            &mut out,
            (0, 0),
            area,
        )
        .unwrap();
        assert_eq!(out.get_pixel(0, 0).0, [33, 26, 90, 137]);
    }

    /// A layer under a solid mask, on top of an opaque background or in a layer set.
    fn bgra_masked_scene(
        version: u32,
        name: &str,
        source: Bitmap,
        level: [u8; 4],
        t: u16,
    ) -> Scene {
        let mut scene = Scene::default();
        scene.version = version;
        let mask = scene.get_mut("mask", 0, true).unwrap().unwrap();
        mask.visible = false;
        mask.bitmap = Some(Bitmap::solid(source.size().0, 1, level).unwrap());
        let image = scene.get_mut(name, 0, true).unwrap().unwrap();
        image.bitmap = Some(source);
        image.transition.mask = Some(("mask".to_owned(), 0));
        image.transition.progress = t;
        image.transition.precision = 2;
        scene
    }

    #[test]
    fn a_masked_member_keeps_its_coverage_in_a_layer_set() {
        for version in [290, 481, 500, 555] {
            let pixel = |source: &Bitmap, t, opacity, copy| {
                let level = [128, 128, 128, 255];
                let mut scene = bgra_masked_scene(version, "g/image", source.clone(), level, t);
                scene.get_mut("g/", 0, true).unwrap();
                let image = scene.get_mut("g/image", 0, false).unwrap().unwrap();
                image.opacity = opacity;
                if copy {
                    let copied = scene.copy_group("g/", (1, 1), (1, 1)).unwrap();
                    copied.get_pixel(0, 0).0
                } else {
                    let out = scene.frame("", (1, 1), [40, 40, 200, 255]).unwrap();
                    out.get_pixel(0, 0).0
                }
            };
            let marked =
                Bitmap::with_native_alpha(surface(1, 1, [200, 120, 60, 255]).unwrap(), true);
            let solid = Bitmap::solid(1, 1, [200, 120, 60, 255]).unwrap();
            assert_eq!(pixel(&marked, 128, 256, false), [120, 80, 130, 255]);
            assert_eq!(pixel(&marked, 255, 256, false), [200, 120, 60, 255]);
            assert_eq!(pixel(&solid, 128, 256, false), [120, 80, 130, 255]);
            assert_eq!(pixel(&solid, 1, 256, false), [40, 40, 200, 255]);
            assert_eq!(pixel(&solid, 128, 200, true), [200, 120, 60, 100]);
            assert_eq!(pixel(&solid, 128, 256, true), [200, 120, 60, 128]);
        }
    }

    #[test]
    fn a_masked_layer_leaves_the_opaque_output_opaque() {
        for version in [290, 481, 500, 555] {
            let source = surface(3, 1, [200, 120, 60, 0]).unwrap();
            let source = Bitmap::with_native_alpha(source, false);
            let mut scene = bgra_masked_scene(version, "image", source, [128, 128, 128, 255], 128);
            // Only the drawn part of the row is written.
            scene.get_mut("image", 0, false).unwrap().unwrap().position = (1, 0);
            let out = scene.frame("", (5, 1), [40, 40, 200, 255]).unwrap();
            let alpha: Vec<_> = out.pixels().map(|pixel| pixel[3]).collect();
            assert_eq!(alpha, [255; 5]);
            // The native row rounds blue up. The shared compositor gives 129.
            assert_eq!(out.get_pixel(1, 0).0, [120, 80, 130, 255]);
            assert_eq!(out.get_pixel(4, 0).0, [40, 40, 200, 255]);
        }
    }

    #[test]
    fn masked_layers_outside_the_canvas_and_past_full_opacity_are_bounded() {
        let source = Bitmap::solid(3, 1, [200, 120, 60, 255]).unwrap();
        for (marked, blend) in [(false, Blend::Add), (true, Blend::Normal)] {
            let pixels = surface(3, 1, [200, 120, 60, 255]).unwrap();
            let source = Bitmap::with_native_alpha(pixels, marked);
            let draw = |opacity| {
                let mut scene = bgra_masked_scene(555, "image", source.clone(), [255; 4], 255);
                let image = scene.get_mut("image", 0, false).unwrap().unwrap();
                image.blend = blend;
                image.opacity = opacity;
                scene.frame("", (3, 1), [40, 40, 200, 255]).unwrap()
            };
            assert_eq!(draw(u16::MAX), draw(256));
        }
        let mut out = surface(1, 1, [1, 2, 3, 4]).unwrap();
        let mut layer = Layer::default();
        layer.transition.progress = 128;
        let (origin, clip) = ((i64::MIN, 0), Rect::new(5, 0, 1, 1));
        draw_transition(
            &layer,
            &source,
            &source,
            (555, false, None),
            &mut out,
            origin,
            clip,
        )
        .unwrap();
        assert_eq!(out.get_pixel(0, 0).0, [1, 2, 3, 4]);
    }

    #[test]
    fn a_247_mask_weights_each_byte_of_the_row() {
        let masked = |width: i64, source: [u8; 4], mask: [u8; 4], opacity, (t, ta)| {
            let mut scene = Scene::default();
            scene.byte_masks = true;
            let layer = scene.get_mut("mask", 0, true).unwrap().unwrap();
            layer.bitmap = Some(Bitmap::solid(width, 1, mask).unwrap());
            layer.visible = false;
            let layer = scene.get_mut("image", 0, true).unwrap().unwrap();
            layer.bitmap = Some(Bitmap::solid(width, 1, source).unwrap());
            layer.opacity = opacity;
            layer.transition.mask = Some(("mask".to_owned(), 0));
            layer.transition.progress = t;
            layer.transition.precision = ta;
            scene
        };
        let row = |scene: &Scene, width, clear| {
            let pixels = scene.frame("", (width, 1), clear).unwrap();
            pixels.pixels().map(|pixel| pixel.0).collect::<Vec<_>>()
        };
        let black = [0, 0, 0, 255];
        let white = [255; 4];

        // Both products round down before they are combined.
        let scene = masked(4, [0, 3, 7, 255], [0; 4], 256, (128, 0));
        assert_eq!(row(&scene, 4, [1, 1, 11, 255]), [[1, 2, 9, 255]; 4]);

        // A negative base borrows from the odd bytes of every group of four.
        // The bytes after the last group use the scalar weight.
        let scene = masked(5, white, [248; 4], 256, (10, 128));
        let (even, odd) = ([138, 137, 138, 255], [137, 138, 137, 255]);
        let expected = [even, odd, even, odd, [138, 138, 138, 255]];
        assert_eq!(row(&scene, 5, black), expected);

        // Every mask channel weights its own byte, and a small weight keeps it.
        let scene = masked(5, white, [248, 0, 250, 255], 256, (10, 128));
        let expected = [
            [138, 0, 255, 255],
            [137, 0, 255, 255],
            [138, 0, 255, 255],
            [137, 0, 255, 255],
            [138, 0, 255, 255],
        ];
        assert_eq!(row(&scene, 5, black), expected);

        // A<256 takes one weight per pixel, from the blue byte.
        let scene = masked(5, white, [0, 0, 248, 255], 128, (10, 128));
        assert_eq!(row(&scene, 5, black), [[69, 69, 69, 255]; 5]);
        let scene = masked(5, white, [0, 0, 250, 255], 128, (10, 128));
        assert_eq!(row(&scene, 5, black), [[127, 127, 127, 255]; 5]);
        let scene = masked(5, white, [255, 255, 0, 255], 128, (10, 128));
        assert_eq!(row(&scene, 5, black), [black; 5]);

        // Three pixels leave only the red byte of the last one for the scalar.
        let scene = masked(3, black, [248; 4], 256, (10, 128));
        let expected = [
            [117, 118, 117, 255],
            [118, 117, 118, 255],
            [118, 118, 117, 255],
        ];
        assert_eq!(row(&scene, 3, white), expected);

        // The row starts at the first byte that is drawn, not at the canvas.
        let mut scene = masked(4, white, [248; 4], 256, (10, 128));
        let layer = scene.get_mut("image", 0, false).unwrap().unwrap();
        layer.position = (1, 0);
        assert_eq!(row(&scene, 5, black), [black, even, odd, even, odd]);

        // A base of 0 or more lends nothing.
        let scene = masked(4, white, [0; 4], 256, (255, 128));
        assert_eq!(row(&scene, 4, black), [[191, 191, 191, 255]; 4]);

        // TA is halved before it meets the mask byte.
        let scene = masked(4, white, [3; 4], 256, (253, 129));
        let (even, odd) = ([125, 124, 125, 255], [124, 125, 124, 255]);
        assert_eq!(row(&scene, 4, black), [even, odd, even, odd]);

        // A 247 row still writes the same BGR bytes when the host keeps
        // a separate alpha value on the destination.
        let uneven = [200, 100, 248, 255];
        let scene = masked(4, [90, 80, 70, 255], uneven, 256, (10, 128));
        let clear = [40, 50, 60, 254];
        let (even, odd) = ([40, 50, 66, 254], [40, 50, 65, 254]);
        assert_eq!(row(&scene, 4, clear), [even, odd, even, odd]);

        // The scalar bytes skip a weight of 1, and treat 256 and above as full.
        let scene = masked(1, white, [0; 4], 256, (1, 0));
        assert_eq!(row(&scene, 1, black), [black]);
        let scene = masked(1, white, [250; 4], 256, (10, 128));
        assert_eq!(row(&scene, 1, black), [white]);
    }

    #[test]
    fn a_247_mask_uses_the_inverse_alpha_plane_and_distinct_opacity_branches() {
        let source = Bitmap::solid(1, 1, [201, 43, 137, 91]).unwrap();
        assert_eq!(
            four_leaf_masked_pixel(&source, Blend::Normal, 173, (118, 15)),
            [70, 126, 114, 255]
        );
        assert_eq!(
            four_leaf_masked_pixel(&source, Blend::Normal, 256, (118, 15)),
            [83, 118, 117, 255]
        );

        let mut marked = Bitmap::from(surface(1, 1, [201, 43, 137, 255]).unwrap());
        marked.mark_alpha();
        // The full-opacity alpha lookup clamps the raw mask to 255, so
        // the decreasing green channel still lands one above its source.
        assert_eq!(
            four_leaf_masked_pixel(&marked, Blend::Normal, 256, (210, 2)),
            [201, 44, 137, 255]
        );
    }

    #[test]
    fn a_247_mask_blends_each_mode_in_its_native_arithmetic_order() {
        let opaque = Bitmap::solid(1, 1, [201, 43, 137, 255]).unwrap();
        let alpha = Bitmap::solid(1, 1, [201, 43, 137, 91]).unwrap();
        for (blend, expected) in [
            (
                Blend::Add,
                [
                    [139, 163, 175],
                    [187, 174, 208],
                    [75, 149, 131],
                    [92, 153, 143],
                ],
            ),
            (
                Blend::Subtract,
                [[99, 72, 69], [127, 39, 50], [61, 117, 94], [71, 105, 87]],
            ),
            (
                Blend::Multiply,
                [[37, 85, 85], [35, 57, 72], [40, 123, 101], [39, 113, 96]],
            ),
            (
                Blend::Screen,
                [
                    [123, 151, 147],
                    [163, 156, 166],
                    [70, 146, 122],
                    [84, 147, 129],
                ],
            ),
            (
                Blend::Lighten,
                [
                    [119, 143, 122],
                    [157, 143, 129],
                    [68, 143, 113],
                    [81, 143, 115],
                ],
            ),
        ] {
            let branches = [(&opaque, 173), (&opaque, 256), (&alpha, 173), (&alpha, 256)];
            for ((source, opacity), [r, g, b]) in branches.into_iter().zip(expected) {
                let pixel = four_leaf_masked_pixel(source, blend, opacity, (118, 15));
                assert_eq!(
                    pixel,
                    [r, g, b, 255],
                    "{blend:?}, {opacity}, {}",
                    source.has_alpha()
                );
            }
        }
    }

    #[test]
    fn a_247_mask_uses_the_table_rows_for_modes_four_and_seven_through_eighteen() {
        // T=118, TA=15 and the blue TID byte 155 give weight 186.
        // Divide's green lookup is floor(43 * 255 / 143) = 76. Its
        // difference -67 becomes -49 after the mask, then -34 at A=173.
        // With MID, the blue inverse byte 155 reduces it to -27 before
        // applying those two weights, even for the green channel.
        let check = four_leaf_table_fixture();
        for (blend, expected) in [
            (
                Blend::Divide,
                [
                    [145, 109, 186],
                    [196, 94, 190],
                    [81, 129, 181],
                    [101, 123, 183],
                ],
            ),
            (
                Blend::Darken,
                [[41, 93, 158], [41, 70, 148], [41, 122, 170], [41, 113, 166]],
            ),
            (
                Blend::Difference,
                [
                    [99, 122, 112],
                    [127, 112, 80],
                    [63, 135, 152],
                    [74, 131, 140],
                ],
            ),
            (
                Blend::Exclusion,
                [
                    [107, 140, 151],
                    [140, 139, 139],
                    [66, 141, 168],
                    [79, 141, 163],
                ],
            ),
            (
                Blend::Overlay,
                [
                    [51, 105, 180],
                    [57, 87, 181],
                    [44, 128, 179],
                    [46, 121, 179],
                ],
            ),
            (
                Blend::ColorDodge,
                [
                    [113, 156, 216],
                    [149, 163, 234],
                    [69, 147, 193],
                    [83, 150, 200],
                ],
            ),
            (
                Blend::ColorBurn,
                [[20, 72, 147], [11, 39, 132], [32, 115, 166], [28, 102, 160]],
            ),
            (
                Blend::LinearBurn,
                [[20, 72, 120], [11, 39, 93], [32, 115, 155], [28, 102, 144]],
            ),
            (
                Blend::HardLight,
                [
                    [99, 95, 181],
                    [128, 73, 182],
                    [63, 124, 179],
                    [75, 115, 179],
                ],
            ),
            (
                Blend::SoftLight,
                [
                    [49, 121, 179],
                    [54, 111, 180],
                    [44, 134, 179],
                    [46, 130, 179],
                ],
            ),
            (
                Blend::VividLight,
                [[67, 72, 185], [80, 39, 189], [51, 115, 181], [56, 102, 182]],
            ),
            (
                Blend::LinearLight,
                [
                    [112, 72, 187],
                    [147, 39, 192],
                    [68, 115, 182],
                    [82, 102, 184],
                ],
            ),
            (
                Blend::PinLight,
                [
                    [93, 114, 179],
                    [118, 101, 179],
                    [60, 131, 179],
                    [70, 126, 179],
                ],
            ),
        ] {
            let branches = [(173, false), (256, false), (173, true), (256, true)];
            for ((opacity, mid), [r, g, b]) in branches.into_iter().zip(expected) {
                assert_eq!(
                    check(blend, opacity, mid),
                    [r, g, b, 207],
                    "{blend:?}, A={opacity}, MID={mid}"
                );
            }
        }
    }

    #[test]
    fn a_247_tid_mask_takes_source_alpha_from_the_blue_mid_byte() {
        let check = four_leaf_table_fixture();
        for (blend, expected) in [
            (Blend::Normal, [[73, 124, 172], [87, 115, 168]]),
            (Blend::Add, [[78, 150, 193], [97, 154, 200]]),
            (Blend::Subtract, [[63, 115, 144], [74, 102, 128]]),
            (Blend::Multiply, [[40, 121, 164], [39, 110, 156]]),
            (Blend::Screen, [[73, 146, 186], [89, 148, 190]]),
            (Blend::Lighten, [[71, 143, 179], [86, 143, 179]]),
        ] {
            for (opacity, [r, g, b]) in [173, 256].into_iter().zip(expected) {
                assert_eq!(
                    check(blend, opacity, true),
                    [r, g, b, 207],
                    "{blend:?}, A={opacity}"
                );
            }
        }
    }

    fn four_leaf_table_fixture() -> impl Fn(Blend, u16, bool) -> [u8; 4] {
        let source = Bitmap::with_native_alpha(surface(1, 1, [201, 43, 137, 0]).unwrap(), false);
        let tid = Bitmap::solid(1, 1, [3, 240, 155, 255]).unwrap();
        let mid = Bitmap::solid(1, 1, [17, 231, 155, 0]).unwrap();
        move |blend, opacity, use_mid| {
            let mut out = surface(1, 1, [41, 143, 179, 207]).unwrap();
            let clip = Rect::image(&out);
            let mut scene = Scene::default();
            let layer = scene.get_mut("image", 0, true).unwrap().unwrap();
            layer.blend = blend;
            layer.opacity = opacity;
            layer.transition.progress = 118;
            layer.transition.precision = 15;
            layer.dib_mask.enabled = use_mid;
            draw_transition(
                layer,
                &source,
                &tid,
                (247, true, use_mid.then_some(&mid)),
                &mut out,
                (0, 0),
                clip,
            )
            .unwrap();
            out.get_pixel(0, 0).0
        }
    }

    fn four_leaf_masked_pixel(
        source: &Bitmap,
        blend: Blend,
        opacity: u16,
        (progress, precision): (u16, i16),
    ) -> [u8; 4] {
        let mask = Bitmap::solid(1, 1, [3, 240, 155, 255]).unwrap();
        let mut out = surface(1, 1, [41, 143, 109, 255]).unwrap();
        let bitmap = Rect::image(&out);
        let mut scene = Scene::default();
        let layer = scene.get_mut("image", 0, true).unwrap().unwrap();
        layer.blend = blend;
        layer.opacity = opacity;
        layer.transition.progress = progress;
        layer.transition.precision = precision;
        draw_transition(
            layer,
            source,
            &mask,
            (247, true, None),
            &mut out,
            (0, 0),
            bitmap,
        )
        .unwrap();
        out.get_pixel(0, 0).0
    }

    #[test]
    fn mask_weights_use_the_same_formula_for_every_precision() {
        // ((128 * TA) >> 1) + (TA >> 1) * T - 128 * TA + T + 1.
        assert_eq!(table(129, 257)[128], 194);
        assert_eq!(table(128, 255)[128], 65);
        assert_eq!(table(100, -1)[128], 65);
        table(256, i32::MAX);
        // Weights stay between 0 and 256.
        assert_eq!(table(255, 128)[255], 256);
        assert_eq!(table(1, 128)[0], 0);
    }

    #[test]
    fn native_tid_scalar_uses_its_own_weights_and_preserves_target_alpha() {
        let mut layer = Layer::default();
        for (blend, marked, progress, precision, src, dst, mask, expected) in [
            (
                Blend::Add,
                false,
                64,
                1,
                [51, 149, 106, 127],
                [2, 0, 128, 15],
                [2, 254, 254, 127],
                [14, 37, 154, 15],
            ),
            (
                Blend::Multiply,
                true,
                1,
                0,
                [2, 67, 127, 255],
                [255, 166, 254, 128],
                [19, 102, 90, 130],
                [253, 165, 253, 128],
            ),
            (
                Blend::Normal,
                true,
                1,
                0,
                [50, 82, 255, 209],
                [2, 255, 0, 2],
                [45, 1, 159, 220],
                [2, 253, 1, 2],
            ),
        ] {
            layer.blend = blend;
            layer.transition.progress = progress;
            layer.transition.precision = precision;
            let source = Bitmap::with_native_alpha(surface(1, 1, src).unwrap(), marked);
            let mask = Bitmap::solid(1, 1, mask).unwrap();
            let mut out = surface(1, 1, dst).unwrap();
            draw_transition(
                &layer,
                &source,
                &mask,
                (555, false, None),
                &mut out,
                (0, 0),
                Rect::new(0, 0, 1, 1),
            )
            .unwrap();
            assert_eq!(out.get_pixel(0, 0).0, expected, "{blend:?}");
        }
    }

    #[test]
    fn full_unmarked_tid_normal_pairs_and_tail_weight_all_bgra_lanes() {
        let mut layer = Layer::default();
        layer.transition.progress = 128;
        layer.transition.precision = -2;
        let source = Bitmap::with_native_alpha(
            Pixels::from_raw(
                5,
                1,
                vec![
                    23, 99, 126, 255, 221, 93, 47, 225, 112, 174, 10, 9, 151, 182, 241, 192, 203,
                    42, 170, 11,
                ],
            )
            .unwrap(),
            false,
        );
        let mask = Bitmap::from(
            Pixels::from_raw(
                5,
                1,
                vec![
                    19, 75, 100, 128, 126, 180, 210, 1, 2, 191, 51, 99, 240, 2, 123, 147, 215, 62,
                    205, 251,
                ],
            )
            .unwrap(),
        );
        let mut out = surface(6, 1, [200, 128, 30, 190]).unwrap();
        draw_transition(
            &layer,
            &source,
            &mask,
            (555, false, None),
            &mut out,
            (1, 0),
            Rect::new(1, 0, 5, 1),
        )
        .unwrap();
        // Drapri dispatches to 0x403274. The destination begins on an odd pixel.
        assert_eq!(
            out.pixels().map(|p| p.0).collect::<Vec<_>>(),
            [
                [200, 128, 30, 190],
                [36, 116, 89, 190],
                [211, 128, 33, 225],
                [112, 128, 14, 149],
                [197, 181, 141, 190],
                [201, 63, 59, 186],
            ]
        );
    }

    #[test]
    fn four_leaf_tid_packed_factor_divides_negative_precision_toward_zero() {
        let mut layer = Layer::default();
        layer.transition.progress = 128;
        layer.transition.precision = -1;
        let source = Bitmap::solid(2, 1, [105, 150, 254, 255]).unwrap();
        let mask = Bitmap::solid(2, 1, [76, 90, 216, 255]).unwrap();
        let mut out = surface(2, 1, [218, 42, 218, 43]).unwrap();
        draw_transition(
            &layer,
            &source,
            &mask,
            (247, true, None),
            &mut out,
            (0, 0),
            Rect::new(0, 0, 2, 1),
        )
        .unwrap();
        assert_eq!(out.get_pixel(0, 0).0, [161, 96, 236, 43]);
        assert_eq!(out.get_pixel(1, 0).0, [179, 78, 236, 43]);
    }

    // The hashes are those of one task, 0x44161c in 290 and 0x425bb4 in 481.
    #[test]
    fn tid_tasks_carry_pairs_in_dib_order_only_in_290() {
        for (version, expected) in [(290, 0x9660ea196bb2c22c_u64), (481, 0x6df718d0e32757ff)] {
            let mut seed = 20_261_129_062_u64 as u32;
            let mut hash = 0xcbf29ce484222325_u64;
            for case in 0..3072 {
                let width = [1, 2, 3, 4, 5, 6, 7, 8, 9, 33, 100][case % 11];
                let height = 2 + (case % 5) as u32;
                let align = (case % 4) as u32;
                let t = [1, 64, 127, 128, 129, 192, 254, 255][case % 8];
                let ta = [
                    -32768, -257, -1, 0, 1, 2, 3, 127, 128, 129, 254, 255, 256, 257, 32767,
                ][case % 15];
                let mut image = || {
                    Pixels::from_fn(width, height, |_, _| {
                        Pixel(std::array::from_fn(|_| {
                            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                            (seed >> 24) as u8
                        }))
                    })
                };
                let source = Bitmap::with_native_alpha(image(), false);
                let target = image();
                let mask = Bitmap::with_native_alpha(image(), false);
                let mut output = Pixels::from_fn(width + align, height, |x, y| {
                    if x < align {
                        Pixel([0; 4])
                    } else {
                        *target.get_pixel(x - align, y)
                    }
                });
                let mut layer = Layer::default();
                layer.transition.progress = t;
                layer.transition.precision = ta;
                draw_transition(
                    &layer,
                    &source,
                    &mask,
                    (version, false, None),
                    &mut output,
                    (align.into(), 0),
                    Rect::new(align.into(), 0, width.into(), height.into()),
                )
                .unwrap();
                for y in 0..height {
                    for x in align..width + align {
                        for byte in output.get_pixel(x, y).0 {
                            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
                        }
                    }
                }
            }
            assert_eq!(hash, expected, "{version}");
        }
    }

    #[test]
    fn a_bitmap_fade_marks_its_target_for_alpha_interpolation() {
        let first = Bitmap::solid(1, 1, [1, 2, 3, 255]).unwrap();
        let mut target = Bitmap::from(surface(1, 1, [9, 9, 9, 255]).unwrap());
        let fade = || BitmapFade::Crossfade(9);
        target.apply_fade(&first, &first, (1, 0), fade()).unwrap();
        assert!(!target.has_alpha());
        target.apply_fade(&first, &first, (0, 0), fade()).unwrap();
        assert!(target.has_alpha());
        assert!(target.cropped(Rect::new(0, 0, 1, 1)).unwrap().has_alpha());
        assert!(target.resized(2, 2, false).unwrap().has_alpha());
        // A decoded picture with one transparent pixel has alpha as well.
        let mut pixels = surface(2, 1, [9, 9, 9, 255]).unwrap();
        pixels.put_pixel(1, 0, Pixel([9, 9, 9, 254]));
        assert!(Bitmap::from(pixels).has_alpha());
    }

    fn masked_scene(source: [u8; 4], mask: [u8; 4], t: u16, ta: i16) -> Scene {
        let mut scene = Scene::default();
        let layer = scene.get_mut("mask", 0, true).unwrap().unwrap();
        layer.bitmap = Some(Bitmap::solid(1, 1, mask).unwrap());
        layer.visible = false;
        let layer = scene.get_mut("set/image", 0, true).unwrap().unwrap();
        layer.bitmap = Some(Bitmap::solid(1, 1, source).unwrap());
        layer.transition.mask = Some(("mask".to_owned(), 0));
        layer.transition.progress = t;
        layer.transition.precision = ta;
        scene
    }

    fn pixel(scene: &Scene, clear: [u8; 4]) -> [u8; 4] {
        let frame = scene.frame("set/", (1, 1), clear).unwrap();
        frame.get_pixel(0, 0).0
    }

    #[test]
    fn a_mask_weight_of_one_draws_nothing() {
        // T=0 hides the layer, so a small opacity makes the weight.
        for (opacity, expected) in [(1, 255), (2, 253)] {
            let mut scene = masked_scene([0, 0, 0, 255], [0, 0, 255, 255], 255, 256);
            let layer = scene.get_mut("set/image", 0, false).unwrap().unwrap();
            layer.opacity = opacity;
            assert_eq!(pixel(&scene, [255; 4])[0], expected);
        }
    }

    #[test]
    fn a_masked_layer_blends_and_fills_transparent_targets() {
        let mut scene = masked_scene([100, 50, 0, 255], [0, 0, 255, 255], 255, 256);
        // A transparent target takes the colour instead of a mix with black.
        assert_eq!(pixel(&scene, [0; 4]), [100, 50, 0, 255]);
        let layer = scene.get_mut("set/image", 0, false).unwrap().unwrap();
        layer.blend = Blend::Add;
        assert_eq!(pixel(&scene, [10, 20, 30, 255]), [110, 70, 30, 255]);
    }

    #[test]
    fn textured_layers_round_to_nearest_and_need_equal_sizes() {
        let textured = |color, red, t, ta, opacity| {
            let mut scene = masked_scene(color, [red, 0, 0, 255], t, ta);
            let layer = scene.get_mut("set/image", 0, false).unwrap().unwrap();
            layer.transition.texture.enabled = true;
            layer.opacity = opacity;
            scene
        };
        // sat(T * (TA + 2) / 512 - red * TA / 2): 1/4 * 66/2 - 4.0157... > 1.
        let white = [255; 4];
        assert_eq!(pixel(&textured(white, 32, 128, 64, 256), [0; 4])[3], 255);
        // Below zero the pixel is gone.
        assert_eq!(pixel(&textured(white, 255, 64, 64, 256), [0; 4])[3], 0);
        // 100 * (128 * 66 / 512 - 128 * 32 / 255) = 43.7, then halved: 21.9.
        let color = [1, 2, 3, 100];
        assert_eq!(pixel(&textured(color, 128, 128, 64, 256), [0; 4])[3], 44);
        assert_eq!(pixel(&textured(color, 128, 128, 64, 128), [0; 4])[3], 22);
        // TA=0 leaves the ordinary draw, whatever T and the mask say.
        assert_eq!(pixel(&textured(white, 255, 0, 0, 256), [0; 4])[3], 255);

        // (3 * 128 + 4 * 128) / 256 = 3.5 rounds up, and so does its alpha.
        let mut scene = textured([3, 0, 0, 101], 0, 256, 0, 256);
        let layer = scene.get_mut("other", 0, true).unwrap().unwrap();
        layer.visible = false;
        layer.bitmap = Some(Bitmap::solid(1, 1, [4, 0, 0, 102]).unwrap());
        let image = scene.get_mut("set/image", 0, false).unwrap().unwrap();
        image.transition.texture.target = Some(("other".to_owned(), 0));
        image.transition.texture.progress = 128;
        assert_eq!(pixel(&scene, [0; 4]), [4, 0, 0, 102]);

        for name in ["mask", "other"] {
            let mut scene = textured(white, 0, 128, 64, 256);
            let image = scene.get_mut("set/image", 0, false).unwrap().unwrap();
            if name == "other" {
                image.transition.mask = None;
                image.transition.texture.target = Some(("other".to_owned(), 0));
                image.transition.texture.progress = 128;
            }
            let layer = scene.get_mut(name, 0, true).unwrap().unwrap();
            layer.bitmap = Some(Bitmap::solid(2, 1, white).unwrap());
            assert!(scene.frame("set/", (1, 1), [0; 4]).is_err(), "{name}");
        }
    }

    #[test]
    fn mask_transition_distinguishes_source_alpha_and_size_errors() {
        let mut scene = Scene::default();
        let layer = scene.get_mut("mask", 0, true).unwrap().unwrap();
        layer.visible = false;
        layer.bitmap = Some(Bitmap::solid(1, 1, [0, 0, 255, 0]).unwrap());
        let layer = scene.get_mut("image", 0, true).unwrap().unwrap();
        layer.bitmap = Some(Bitmap::solid(1, 1, [240, 10, 0, 128]).unwrap());
        layer.transition = Transition {
            mask: Some(("mask".to_owned(), 0)),
            progress: 128,
            precision: 256,
            ..Transition::default()
        };
        assert_eq!(
            scene
                .frame("", (1, 1), [0, 0, 0, 255])
                .unwrap()
                .get_pixel(0, 0)[0],
            120
        );
        scene.get_mut("mask", 0, false).unwrap().unwrap().bitmap = Some(test_mask());
        assert!(scene.frame("", (1, 1), [0; 4]).is_err());
        scene
            .get_mut("image", 0, false)
            .unwrap()
            .unwrap()
            .transition
            .progress = 256;
        assert!(scene.frame("", (1, 1), [0; 4]).is_ok());
    }
}
