use crate::{Pixel, Pixels};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Blend {
    #[default]
    Normal,
    Add,
    Subtract,
    Multiply,
    Divide,
    Screen,
    Lighten,
    Darken,
    Difference,
    Exclusion,
    Overlay,
    ColorDodge,
    ColorBurn,
    LinearBurn,
    HardLight,
    SoftLight,
    VividLight,
    LinearLight,
    PinLight,
}

impl Blend {
    pub fn from_mode(mode: i64) -> Option<Self> {
        Some(match mode {
            0 => Self::Normal,
            1 => Self::Add,
            2 => Self::Subtract,
            3 => Self::Multiply,
            4 => Self::Divide,
            5 => Self::Screen,
            6 => Self::Lighten,
            7 => Self::Darken,
            8 => Self::Difference,
            9 => Self::Exclusion,
            10 => Self::Overlay,
            11 => Self::ColorDodge,
            12 => Self::ColorBurn,
            13 => Self::LinearBurn,
            14 => Self::HardLight,
            15 => Self::SoftLight,
            16 => Self::VividLight,
            17 => Self::LinearLight,
            18 => Self::PinLight,
            _ => return None,
        })
    }

    pub(super) fn channel(self, src: u32, dst: u32) -> u32 {
        match self {
            Self::Normal => src,
            Self::Add => (src + dst).min(255),
            Self::Subtract => src.saturating_sub(dst),
            Self::Multiply => src * dst / 255,
            Self::Divide => (255 * src / dst.max(1)).min(255),
            Self::Screen => src + dst - src * dst / 255,
            Self::Lighten => src.max(dst),
            Self::Darken => src.min(dst),
            Self::Difference => src.abs_diff(dst),
            Self::Exclusion => src + dst - 2 * (src * dst / 255),
            Self::Overlay => overlay(src, dst),
            Self::ColorDodge => (dst * 256 / (256 - src)).min(255),
            Self::ColorBurn => 255_u32.saturating_sub((255 - dst) * 256 / (src + 1)),
            Self::LinearBurn => (src + dst).saturating_sub(255),
            Self::HardLight => overlay(dst, src),
            Self::SoftLight => soft_light(src, dst),
            Self::VividLight => match src {
                0 => 0,
                1..=127 => (src * 510 + dst * 255).saturating_sub(65025) / (2 * src),
                128..=254 => (dst * 255 / (510 - 2 * src)).min(255),
                _ => 255,
            },
            Self::LinearLight => (2 * src + dst).saturating_sub(256).min(255),
            Self::PinLight if src < 128 => dst.min(2 * src),
            Self::PinLight => dst.max(2 * src - 255),
        }
    }
}

fn overlay(src: u32, dst: u32) -> u32 {
    match dst {
        0..=127 => src * (2 * dst) / 255,
        128 => src,
        _ => (src * (512 - 2 * dst) / 255 + 2 * dst - 1) & 255,
    }
}

fn soft_light(src: u32, dst: u32) -> u32 {
    let root = f64::from(256 - dst).sqrt();
    let (curve, shift) = if src >= 128 && dst <= 32 {
        (root * f64::from(768 - 8 * dst), 15)
    } else {
        (root, if src < 128 { 15 } else { 16 })
    };
    let weight = (16_384.0 - curve) as i32;
    (dst as i32 + (((src as i32 - 128) * weight) >> shift)).clamp(0, 255) as u32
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
    blit_pixels(target, source, position, clip, opacity, blend, true);
}

pub(super) fn blit_pixels(
    target: &mut Pixels,
    source: &Pixels,
    position: (i64, i64),
    clip: Rect,
    opacity: u16,
    blend: Blend,
    use_alpha: bool,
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
            let mut src = *source.get_pixel((col - x) as u32, (row - y) as u32);
            if !use_alpha {
                src[3] = 255;
            }
            let dst = target.get_pixel_mut(col as u32, row as u32);
            paint(dst, src, opacity, blend);
        }
    }
}

pub(super) fn paint(dst: &mut Pixel<u8>, src: Pixel<u8>, opacity: u16, blend: Blend) {
    if dst[3] == 255
        && !matches!(
            blend,
            Blend::Normal
                | Blend::Add
                | Blend::Subtract
                | Blend::Multiply
                | Blend::Screen
                | Blend::Lighten
        )
    {
        let weight = ((i32::from(src[3]) + 1) * i32::from(opacity.min(256))) >> 8;
        for index in 0..3 {
            let target = u32::from(dst[index]);
            let change = blend.channel(u32::from(src[index]), target) as i32 - target as i32;
            dst[index] = (target as i32 + ((change * weight) >> 8)) as u8;
        }
        return;
    }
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
        for (mode, expected) in [
            (0, [80, 160, 10]),
            (1, [240, 240, 30]),
            (2, [0, 80, 0]),
            (3, [50, 50, 0]),
            (5, [190, 190, 30]),
            (6, [160, 160, 20]),
        ] {
            let mut dst = Pixel([160, 80, 20, 255]);
            let blend = Blend::from_mode(mode).unwrap();
            paint(&mut dst, Pixel([80, 160, 10, 255]), 256, blend);
            let [r, g, b] = expected;
            assert_eq!(dst, Pixel([r, g, b, 255]), "mode {mode}");
        }
        assert!(Blend::from_mode(19).is_none());
    }

    #[test]
    fn advanced_modes_match_the_integer_table_entries() {
        for (mode, expected) in [
            (4, 131),
            (7, 91),
            (8, 86),
            (9, 142),
            (10, 153),
            (11, 255),
            (12, 38),
            (13, 13),
            (14, 126),
            (15, 158),
            (16, 145),
            (17, 103),
            (18, 177),
        ] {
            let blend = Blend::from_mode(mode).unwrap();
            assert_eq!(blend.channel(91, 177), expected, "mode {mode}");
        }
        assert_eq!(Blend::Divide.channel(0, 0), 0);
        assert_eq!(Blend::Divide.channel(91, 0), 255);
        assert_eq!(Blend::Overlay.channel(91, 128), 91);
        assert_eq!(Blend::VividLight.channel(0, 178), 0);
        assert_eq!(Blend::VividLight.channel(193, 97), 199);
        assert_eq!(Blend::VividLight.channel(255, 0), 255);
        assert_eq!(Blend::PinLight.channel(219, 136), 183);
        // src, dst and the Drapri `0x462ac0–0x462c0d` entry worked out by hand.
        for (src, dst, expected) in [
            (255, 32, 65),
            (255, 0, 15),
            (200, 16, 30),
            (255, 33, 64),
            (127, 32, 31),
            (128, 200, 200),
            (0, 200, 136),
        ] {
            assert_eq!(Blend::SoftLight.channel(src, dst), expected, "{src} {dst}");
        }
        assert_eq!(Blend::PinLight.channel(127, 200), 200);
        assert_eq!(Blend::PinLight.channel(128, 0), 1);
    }

    #[test]
    fn transparent_groups_keep_source_color() {
        let mut dst = Pixel([255, 255, 255, 0]);
        paint(&mut dst, Pixel([100, 200, 51, 255]), 128, Blend::Multiply);
        assert_eq!(dst, Pixel([100, 200, 51, 128]));
    }
}
