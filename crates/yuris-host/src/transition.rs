use std::io;

use crate::composite::paint;
use crate::{Bitmap, Blend, Layer, Pixel, Pixels, Rect};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Transition {
    pub mask: Option<(String, i64)>,
    pub progress: u16,
    pub precision: u16,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            mask: None,
            progress: 256,
            precision: 0,
        }
    }
}

impl Transition {
    pub(crate) fn hidden(&self) -> bool {
        self.mask.is_some() && self.progress == 0
    }
}

impl Bitmap {
    /// CG MID copies the mask at command time, including when it is hidden.
    pub fn replace_alpha(&mut self, mask: &Self) -> io::Result<()> {
        same_size(self, mask, "CG MID")?;
        for (x, y, target) in self.pixels_mut()?.enumerate_pixels_mut() {
            target[3] = mask.pixel((i64::from(x), i64::from(y))).unwrap()[2];
        }
        Ok(())
    }
}

pub(crate) fn draw_transition(
    layer: &Layer,
    source: &Bitmap,
    mask: &Bitmap,
    out: &mut Pixels,
    origin: (i64, i64),
    clip: Rect,
) -> io::Result<()> {
    same_size(source, mask, "CG TID")?;
    let (width, height) = source.size();
    let bounds = Rect::new(origin.0, origin.1, width, height).intersect(clip);
    let weights = table(layer.transition.progress, layer.transition.precision)
        .map(|weight| (weight * i32::from(layer.opacity)) >> 8);
    let transparent = source.has_transparency();
    for y in bounds.top..bounds.bottom {
        for x in bounds.left..bounds.right {
            let point = (x - origin.0, y - origin.1);
            let weight = weights[usize::from(mask.pixel(point).unwrap()[2])];
            if weight <= 1 {
                continue;
            }
            let src = source.pixel(point).unwrap();
            let dst = out.get_pixel_mut(x as u32, y as u32);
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

fn table(progress: u16, precision: u16) -> [i32; 256] {
    let (t, ta) = (i32::from(progress), i32::from(precision));
    std::array::from_fn(|blue| {
        let blue = blue as i32;
        if ta == 256 {
            if blue >= 256 - t { 256 } else { 0 }
        } else {
            (((blue * ta) >> 1) + (ta >> 1) * t - 128 * ta + t + 1).clamp(0, 256)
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
