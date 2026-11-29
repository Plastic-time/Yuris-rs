use std::io;

use crate::bitmap::extent;
use crate::composite::paint;
use crate::{Bitmap, Blend, Pixel, Pixels, Rect, surface};

/// Uploaded texels are kept separately from the editable CG bitmap.
#[derive(Clone)]
pub struct Texture {
    bitmap: Bitmap,
}

impl Texture {
    pub fn upload(source: &Bitmap) -> Self {
        Self {
            bitmap: source.clone(),
        }
    }

    /// TEXCOPY reads CPU pixels using the destination dimensions and row pitch.
    pub fn copy_from(source: &Bitmap, size: (i64, i64)) -> io::Result<Self> {
        if source.size() == size {
            return Ok(Self::upload(source));
        }
        extent(size.0, size.1)?;
        let source_size = source.size();
        if size.0 * size.1 > source_size.0 * source_size.1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "CGACT TEXCOPY reads past the source bitmap",
            ));
        }
        let mut image = surface(size.0, size.1, [0; 4])?;
        for (index, pixel) in image.pixels_mut().enumerate() {
            let index = index as i64;
            *pixel = Pixel(
                source
                    .pixel((index % source_size.0, index / source_size.0))
                    .unwrap(),
            );
        }
        Ok(Self {
            bitmap: image.into(),
        })
    }

    pub fn bitmap(&self) -> &Bitmap {
        &self.bitmap
    }

    /// CG TEX uses the original dimensions in single precision for the pivot.
    pub fn initial_center(&self) -> (i64, i64) {
        let (width, height) = self.bitmap.size();
        ((width as f32 * 0.5) as i64, (height as f32 * 0.5) as i64)
    }
}

/// An uploaded bitmap's FX/FY, FBX/FBY, FRX/FRY/FRZ and FCX/FCY state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureTransform {
    pub position: (i64, i64),
    pub scale: (i64, i64),
    pub rotation: [f32; 3],
    pub center: (i64, i64),
}

impl Default for TextureTransform {
    fn default() -> Self {
        Self {
            position: (0, 0),
            scale: (10_000, 10_000),
            rotation: [0.0; 3],
            center: (0, 0),
        }
    }
}

#[derive(Clone, Copy)]
pub struct TextureDraw {
    pub transform: TextureTransform,
    pub origin: (i64, i64),
    pub clip: Rect,
    pub opacity: u16,
    pub blend: Blend,
}

impl TextureDraw {
    pub fn draw(self, target: &mut Pixels, source: &Bitmap) {
        self.draw_with(target, source, |_, color| color);
    }

    /// Draws into a surface whose stored RGBA will be read back by the VM.
    pub fn readback(self, target: &mut Pixels, source: &Bitmap) {
        self.readback_with(target, source, |_, color| color);
    }

    pub(crate) fn draw_with(
        self,
        target: &mut Pixels,
        source: &Bitmap,
        shade: impl FnMut(TextureSample, [u8; 4]) -> [u8; 4],
    ) {
        self.raster(target, source, shade, paint);
    }

    pub(crate) fn readback_with(
        self,
        target: &mut Pixels,
        source: &Bitmap,
        shade: impl FnMut(TextureSample, [u8; 4]) -> [u8; 4],
    ) {
        self.raster(target, source, shade, paint_readback);
    }

    fn raster(
        self,
        target: &mut Pixels,
        source: &Bitmap,
        mut shade: impl FnMut(TextureSample, [u8; 4]) -> [u8; 4],
        compose: impl Fn(&mut Pixel<u8>, Pixel<u8>, u16, Blend),
    ) {
        let (width, height) = source.size();
        if width == 0 || height == 0 || self.opacity == 0 {
            return;
        }
        let geometry = Geometry::new(self.transform, self.origin);
        // The X uploader expands the first narrow tile to 512. Y uses
        // the power-of-two size table even for the first tile.
        let tiles = [
            AxisTiles::new(width, 512, 512),
            AxisTiles::new(height, 256, 16),
        ];
        let (x_end, y_end) = (tiles[0].extent, tiles[1].extent);
        let clip = geometry
            .bounds(x_end, y_end)
            .intersect(self.clip)
            .intersect(Rect::image(target));
        for y in clip.top..clip.bottom {
            for x in clip.left..clip.right {
                let axes = geometry.source(x as f64, y as f64);
                if !(0.0..x_end).contains(&axes[0]) || !(0.0..y_end).contains(&axes[1]) {
                    continue;
                }
                let sample = TextureSample(std::array::from_fn(|axis| {
                    tiles[axis].sample(axes[axis], geometry.base[axis], geometry.scale[axis])
                }));
                let color = shade(sample, sample.read(source));
                compose(
                    target.get_pixel_mut(x as u32, y as u32),
                    Pixel(color),
                    self.opacity,
                    self.blend,
                );
            }
        }
    }
}

fn paint_readback(dst: &mut Pixel<u8>, src: Pixel<u8>, opacity: u16, blend: Blend) {
    if blend != Blend::Normal {
        paint(dst, src, opacity, blend);
        return;
    }
    // Drapri 0x40d002 clamps diffuse opacity to 255. 0x40db83–0x40dba2
    // select SRCALPHA/INVSRCALPHA for color and alpha in the render target.
    let alpha = f64::from(opacity.min(255)) * f64::from(src[3]) / (255.0 * 255.0);
    for index in 0..3 {
        dst[index] =
            (f64::from(src[index]) * alpha + f64::from(dst[index]) * (1.0 - alpha)).round() as u8;
    }
    dst[3] = (255.0 * alpha * alpha + f64::from(dst[3]) * (1.0 - alpha)).round() as u8;
}

/// XYZRHW vertices are already in screen space. Rotating their XY plane
/// around FC leaves an affine, two-dimensional map to the raster.
struct Geometry {
    base: [f64; 2],
    scale: [f64; 2],
    start: [f64; 2],
    horizontal: [f64; 2],
    vertical: [f64; 2],
    determinant: f64,
}

impl Geometry {
    fn new(transform: TextureTransform, origin: (i64, i64)) -> Self {
        let (x, y) = transform.position;
        let base = [x as f64 / 100.0 - 0.5, y as f64 / 100.0 - 0.5];
        let scale = [
            transform.scale.0 as f64 / 10_000.0,
            transform.scale.1 as f64 / 10_000.0,
        ];
        let center = [
            transform.center.0 as f64 / 100.0,
            transform.center.1 as f64 / 100.0,
        ];
        // Drapri 0x40ceac and 0x40d76a: remove the pivot, apply D3DX
        // roll Z, pitch X, yaw Y to the vertex, then restore the pivot.
        // FRX is the yaw argument. FRY is the pitch argument.
        let [yaw, pitch, roll] = transform.rotation.map(|angle| {
            let radians = (f64::from(angle) / 100.0 * f64::from(0.017_453_292_f32)) as f32;
            f64::from(radians).sin_cos()
        });
        let rotate = |x, y| {
            let rx = x * roll.1 - y * roll.0;
            let ry = x * roll.0 + y * roll.1;
            [rx * yaw.1 + ry * pitch.0 * yaw.0, ry * pitch.1]
        };
        let [x, y] = rotate(base[0] - center[0], base[1] - center[1]);
        let horizontal = rotate(scale[0], 0.0);
        let vertical = rotate(0.0, scale[1]);
        Self {
            base,
            scale,
            start: [
                x + center[0] + origin.0 as f64,
                y + center[1] + origin.1 as f64,
            ],
            horizontal,
            vertical,
            determinant: horizontal[0] * vertical[1] - vertical[0] * horizontal[1],
        }
    }

    fn source(&self, x: f64, y: f64) -> [f64; 2] {
        let x = x - self.start[0];
        let y = y - self.start[1];
        let [a, c] = self.horizontal;
        let [b, d] = self.vertical;
        [
            (d * x - b * y) / self.determinant,
            (a * y - c * x) / self.determinant,
        ]
    }

    fn bounds(&self, width: f64, height: f64) -> Rect {
        let axis = |i: usize| {
            let start = self.start[i];
            let dx = width * self.horizontal[i];
            let dy = height * self.vertical[i];
            (
                (start + dx.min(0.0) + dy.min(0.0)).ceil() as i64,
                ((start + dx.max(0.0) + dy.max(0.0)).floor() as i64).saturating_add(1),
            )
        };
        let (left, right) = axis(0);
        let (top, bottom) = axis(1);
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }
}

struct AxisTiles {
    extent: f64,
    cap: i64,
    tail: i64,
    last: i64,
}

impl AxisTiles {
    fn new(size: i64, cap: i64, first_minimum: i64) -> Self {
        let last = (size - 1) / cap * cap;
        let minimum = if last == 0 { first_minimum } else { 16 };
        let tail = (((size - last) as u64).next_power_of_two() as i64).max(minimum);
        // Once both bilinear taps are past the image, the transparent
        // padding makes no contribution. The quarter-texel UV correction
        // is included in the one-texel margin.
        Self {
            extent: (last + tail).min(size + 1) as f64,
            cap,
            tail,
            last,
        }
    }

    fn sample(&self, source: f64, base: f64, scale: f64) -> AxisSample {
        let tile = source as i64 / self.cap * self.cap;
        let span = if tile == self.last {
            self.tail
        } else {
            self.cap
        };
        // The vertex adds one quarter of the signed 16.16 screen-coordinate
        // remainder to its texture-coordinate endpoint (0x40d49b–0x40d51b).
        let correction = |edge: i64| ((base + edge as f64 * scale) * 65536.0).trunc() % 65536.0;
        let left = correction(tile);
        let right = correction(tile + span);
        let t = (source - tile as f64) / span as f64;
        let position = source + (left + (right - left) * t) / 262144.0 - 0.5;
        let floor = position.floor();
        let clamp = |pixel: i64| pixel.clamp(tile, tile + span - 1);
        AxisSample {
            low: clamp(floor as i64),
            high: clamp(floor as i64 + 1),
            fraction: position - floor,
        }
    }
}

#[derive(Clone, Copy)]
struct AxisSample {
    low: i64,
    high: i64,
    fraction: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct TextureSample([AxisSample; 2]);

impl TextureSample {
    pub(crate) fn read(self, source: &Bitmap) -> [u8; 4] {
        let [x, y] = self.0;
        let at = |x, y| source.pixel((x, y)).unwrap_or([0; 4]);
        let upper_left = at(x.low, y.low);
        let upper_right = at(x.high, y.low);
        let lower_left = at(x.low, y.high);
        let lower_right = at(x.high, y.high);
        let lerp = |a, b, t| a + (b - a) * t;
        std::array::from_fn(|i| {
            let upper = lerp(
                f64::from(upper_left[i]),
                f64::from(upper_right[i]),
                x.fraction,
            );
            let lower = lerp(
                f64::from(lower_left[i]),
                f64::from(lower_right[i]),
                x.fraction,
            );
            lerp(upper, lower, y.fraction).round() as u8
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_is_a_snapshot_and_copy_uses_destination_pitch() {
        let mut image = Pixels::from_fn(5, 3, |x, y| Pixel([(x + 5 * y) as u8, 7, 19, 255]));
        image.put_pixel(4, 0, Pixel([89, 93, 97, 107]));
        let mut source = Bitmap::from(image);
        let texture = Texture::upload(&source);
        assert_eq!(texture.initial_center(), (2, 1));
        let second = Texture::copy_from(&source, (3, 4)).unwrap();
        source.pixels_mut().unwrap().put_pixel(4, 0, Pixel([5; 4]));
        assert_eq!(texture.bitmap().pixel((4, 0)), Some([89, 93, 97, 107]));
        assert_eq!(second.bitmap().pixel((1, 1)), Some([89, 93, 97, 107]));
        assert!(Texture::copy_from(&source, (4, 4)).is_err());
    }

    #[test]
    fn rotates_scaled_edges_about_the_canvas_pivot() {
        let g = Geometry::new(
            TextureTransform {
                position: (275, 125),
                scale: (12_500, 15_000),
                rotation: [0.0, 0.0, 9000.0],
                center: (225, 75),
            },
            (3, 2),
        );
        assert_eq!(g.start, [5.25, 2.75]);
        // Swap the scaled X and Y axes at +90°. The height axis reverses.
        let [u, v] = g.source(5.25 - 4.5, 2.75 + 1.25);
        assert!((u - 1.0).abs() < 1e-6);
        assert!((v - 3.0).abs() < 1e-6);
    }

    #[test]
    fn projects_roll_then_pitch_then_yaw_to_screen_without_perspective() {
        let g = Geometry::new(
            TextureTransform {
                position: (50, 50),
                scale: (20_000, 10_000),
                rotation: [6000.0, -3000.0, 9000.0],
                center: (0, 0),
            },
            (0, 0),
        );
        // Source (2, 3) scales to (4, 3, 0). Roll gives (-3, 4, 0),
        // pitch gives (-3, 2√3, -2), and yaw gives x=-1.5-√3.
        let root = 3.0_f64.sqrt();
        let [u, v] = g.source(-1.5 - root, 2.0 * root);
        assert!((u - 2.0).abs() < 1e-6);
        assert!((v - 3.0).abs() < 1e-6);
    }

    #[test]
    fn linear_filter_uses_signed_quarter_texel_correction_and_transparent_padding() {
        let source = Bitmap::from(Pixels::from_fn(2, 3, |x, y| {
            Pixel([
                (8 + 128 * x + 32 * y) as u8,
                (12 + 64 * x + 40 * y) as u8,
                (25 + 32 * x + 40 * y) as u8,
                255,
            ])
        }));
        let mut target = surface(5, 7, [0; 4]).unwrap();
        TextureDraw {
            transform: TextureTransform {
                position: (175, 250),
                ..TextureTransform::default()
            },
            origin: (0, 0),
            clip: Rect::new(0, 0, 5, 7),
            opacity: 256,
            blend: Blend::Normal,
        }
        .draw(&mut target, &source);
        // (2,3) interpolates texels x=0 and x=1 with weight 5/16,
        // then rows 0 and 1 with weight 1/2.
        assert_eq!(target.get_pixel(2, 3).0, [64, 52, 55, 255]);
        // (3,3) straddles the last column and the transparent padding.
        assert_eq!(target.get_pixel(3, 3).0, [105, 66, 53, 175]);
        assert_eq!(target.get_pixel(4, 3).0, [0; 4]);
    }

    #[test]
    fn uploader_keeps_large_tiles_distinct_from_the_padded_tail() {
        let tiles = AxisTiles::new(533, 512, 512);
        assert_eq!((tiles.last, tiles.tail, tiles.extent), (512, 32, 534.0));
        let left = tiles.sample(511.75, 0.0, 1.0);
        assert_eq!((left.low, left.high), (511, 511));
        let right = tiles.sample(512.25, 0.0, 1.0);
        assert_eq!((right.low, right.high), (512, 512));
    }

    #[test]
    fn negative_vertex_coordinates_keep_a_signed_texture_offset() {
        let sample = AxisTiles::new(5, 512, 512).sample(1.25, -0.5, 1.0);
        assert_eq!((sample.low, sample.high), (0, 1));
        // The endpoints contribute -1/8 and +1/8 texel. At edge
        // coordinate 1.25, t = 5/2048 between those endpoints.
        assert_eq!(sample.fraction, 0.625_610_351_562_5);
    }

    #[test]
    fn small_height_keeps_its_own_tile_and_uv_phase() {
        let width = AxisTiles::new(5, 512, 512);
        let height = AxisTiles::new(5, 256, 16);
        assert_eq!(width.tail, 512);
        assert_eq!(height.tail, 16);
        // A 16-pixel tile at base 1/4 and scale 65/64 has end phase 1/2.
        // At source edge 2, lerp the UV endpoint corrections by 1/8.
        assert_eq!(height.sample(2.0, 0.25, 65.0 / 64.0).fraction, 0.570_312_5);

        let source = Bitmap::from(Pixels::from_fn(1, 5, |_, y| {
            Pixel([if y == 2 { 233 } else { 0 }, 57, 89, 255])
        }));
        let mut target = surface(1, 5, [0; 4]).unwrap();
        TextureDraw {
            transform: TextureTransform {
                position: (50, 75),
                scale: (10_000, 10_400),
                ..TextureTransform::default()
            },
            origin: (0, 0),
            clip: Rect::new(0, 0, 1, 5),
            opacity: 256,
            blend: Blend::Normal,
        }
        .draw(&mut target, &source);
        // The 16-pixel Y tile spans screen y=0.25 to 16.89. At y=2,
        // the corrected texture coordinate weights source row 2 by ~0.2620.
        assert_eq!(target.get_pixel(0, 2).0, [61, 57, 89, 255]);
    }

    #[test]
    fn readback_stores_normal_blend_channels_and_blends_alpha_as_a_channel() {
        let source = Bitmap::solid(1, 1, [111, 177, 231, 153]).unwrap();
        let mut target = surface(3, 2, [29, 67, 101, 47]).unwrap();
        let draw = TextureDraw {
            transform: TextureTransform {
                position: (50, 50),
                ..TextureTransform::default()
            },
            origin: (1, 0),
            clip: Rect::new(1, 0, 1, 1),
            opacity: 170,
            blend: Blend::Normal,
        };
        // 153/255 × 170/255 = 2/5. The blend multiplies the modulated alpha
        // channel (102) by that same factor as RGB.
        draw.readback(&mut target, &source);
        assert_eq!(target.get_pixel(1, 0).0, [62, 111, 153, 69]);
        assert_eq!(target.get_pixel(2, 0).0, [29, 67, 101, 47]);

        let mut clear = surface(3, 2, [0; 4]).unwrap();
        draw.readback_with(&mut clear, &source, |sample, color| {
            assert_eq!(sample.read(&source), color);
            color
        });
        assert_eq!(clear.get_pixel(1, 0).0, [44, 71, 92, 41]);

        let source = Bitmap::solid(1, 1, [240, 100, 200, 153]).unwrap();
        let mut clear = surface(3, 2, [0; 4]).unwrap();
        TextureDraw {
            opacity: 256,
            ..draw
        }
        .readback(&mut clear, &source);
        assert_eq!(clear.get_pixel(1, 0).0, [144, 60, 120, 92]);
    }
}
