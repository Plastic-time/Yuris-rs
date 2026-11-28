use crate::{Pixel, Pixels};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Blend {
    #[default]
    Normal,
    Add,
    Subtract,
    Multiply,
    Screen,
    Lighten,
}

impl Blend {
    pub fn from_mode(mode: i64) -> Option<Self> {
        Some(match mode {
            0 => Self::Normal,
            1 => Self::Add,
            2 => Self::Subtract,
            3 => Self::Multiply,
            5 => Self::Screen,
            6 => Self::Lighten,
            _ => return None,
        })
    }

    fn channel(self, src: u32, dst: u32) -> u32 {
        match self {
            Self::Normal => src,
            Self::Add => (src + dst).min(255),
            Self::Subtract => dst.saturating_sub(src),
            Self::Multiply => (src * dst + 127) / 255,
            Self::Screen => 255 - ((255 - src) * (255 - dst) + 127) / 255,
            Self::Lighten => src.max(dst),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub left: i64,
    pub top: i64,
    pub right: i64,
    pub bottom: i64,
}

impl Rect {
    pub fn new(x: i64, y: i64, width: i64, height: i64) -> Self {
        Self {
            left: x,
            top: y,
            right: x.saturating_add(width),
            bottom: y.saturating_add(height),
        }
    }

    pub fn image(image: &Pixels) -> Self {
        Self::new(0, 0, image.width().into(), image.height().into())
    }

    pub fn intersect(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }
}

pub fn blit(
    target: &mut Pixels,
    source: &Pixels,
    position: (i64, i64),
    clip: Rect,
    opacity: u16,
    blend: Blend,
) {
    let (x, y) = position;
    let bounds = Rect::new(x, y, source.width().into(), source.height().into())
        .intersect(clip)
        .intersect(Rect::image(target));
    if opacity == 0 || bounds.left >= bounds.right || bounds.top >= bounds.bottom {
        return;
    }
    for row in bounds.top..bounds.bottom {
        for col in bounds.left..bounds.right {
            let src = *source.get_pixel((col - x) as u32, (row - y) as u32);
            let dst = target.get_pixel_mut(col as u32, row as u32);
            paint(dst, src, opacity, blend);
        }
    }
}

pub(super) fn paint(dst: &mut Pixel<u8>, src: Pixel<u8>, opacity: u16, blend: Blend) {
    let sa = (u32::from(opacity.min(256)) * u32::from(src[3]) + 128) / 256;
    if sa == 0 {
        return;
    }
    let da = u32::from(dst[3]);
    if da == 0 || sa == 255 && blend == Blend::Normal {
        *dst = Pixel([src[0], src[1], src[2], sa as u8]);
        return;
    }
    let source_only = sa * (255 - da);
    let target_only = da * (255 - sa);
    let overlap = sa * da;
    let coverage = source_only + target_only + overlap;
    for i in 0..3 {
        let s = u32::from(src[i]);
        let d = u32::from(dst[i]);
        let mixed = source_only * s + target_only * d + overlap * blend.channel(s, d);
        dst[i] = ((mixed + coverage / 2) / coverage) as u8;
    }
    dst[3] = ((coverage + 127) / 255) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface;

    #[test]
    fn draws_translated_pixels_with_nested_clipping_and_opacity() {
        let mut target = surface(3, 2, [0, 0, 100, 255]).unwrap();
        let mut source = surface(2, 2, [200, 0, 0, 128]).unwrap();
        source.put_pixel(1, 0, Pixel([0, 200, 0, 128]));
        blit(
            &mut target,
            &source,
            (-1, 0),
            Rect::new(0, 0, 2, 1),
            128,
            Blend::Normal,
        );
        assert_eq!(*target.get_pixel(0, 0), Pixel([0, 50, 75, 255]));
        assert_eq!(*target.get_pixel(1, 0), Pixel([0, 0, 100, 255]));
        assert_eq!(*target.get_pixel(0, 1), Pixel([0, 0, 100, 255]));
    }

    #[test]
    fn blends_the_modes_used_by_the_samples() {
        for (mode, expected) in [(0, 80), (1, 240), (2, 80), (3, 50), (5, 190), (6, 160)] {
            let mut dst = Pixel([160, 160, 160, 255]);
            let blend = Blend::from_mode(mode).unwrap();
            paint(&mut dst, Pixel([80, 80, 80, 255]), 256, blend);
            assert_eq!(
                dst,
                Pixel([expected, expected, expected, 255]),
                "mode {mode}"
            );
        }
        assert!(Blend::from_mode(4).is_none());
    }

    #[test]
    fn transparent_groups_keep_source_color() {
        let mut dst = Pixel([255, 255, 255, 0]);
        paint(&mut dst, Pixel([100, 200, 51, 255]), 128, Blend::Multiply);
        assert_eq!(dst, Pixel([100, 200, 51, 128]));
    }
}
