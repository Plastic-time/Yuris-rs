use std::{cell::Cell, io};
use yuris_core::x87::Precision;

use crate::bitmap::extent;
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
    pub version: u32,
    pub mode: Option<i8>,
    pub transform: TextureTransform,
    pub origin: (i64, i64),
    pub clip: Rect,
    pub opacity: u16,
    pub blend: Blend,
}

/// Texture stages and framebuffer blending retained by the same D3D device.
#[derive(Clone, Default)]
pub struct TextureDevice {
    mode: Cell<Option<Blend>>,
}

impl TextureDraw {
    pub fn draw(self, target: &mut Pixels, source: &Bitmap) {
        self.draw_on(target, source, &TextureDevice::default());
    }

    /// Draws into a surface whose stored RGBA will be read back by the VM.
    pub fn readback(self, target: &mut Pixels, source: &Bitmap) {
        self.readback_on(target, source, &TextureDevice::default());
    }

    pub fn draw_on(self, target: &mut Pixels, source: &Bitmap, device: &TextureDevice) {
        if self.opacity != 0 {
            self.readback_on(target, source, device);
        }
    }

    pub fn readback_on(self, target: &mut Pixels, source: &Bitmap, device: &TextureDevice) {
        self.render_native(target, source, device, false, false, |_, color| color);
    }

    pub(crate) fn draw_shaded_on(
        self,
        target: &mut Pixels,
        source: &Bitmap,
        device: &TextureDevice,
        (padded, readback): (bool, bool),
        shade: impl FnMut(TextureSample, [u8; 4]) -> [u8; 4],
    ) {
        if readback || self.opacity != 0 {
            self.render_native(target, source, device, padded, true, shade);
        }
    }

    fn render_native(
        self,
        target: &mut Pixels,
        source: &Bitmap,
        device: &TextureDevice,
        padded: bool,
        shader: bool,
        shade: impl FnMut(TextureSample, [u8; 4]) -> [u8; 4],
    ) {
        let Some(source) = TextureTiles::new(source) else {
            return;
        };
        let requested = self
            .mode
            .map_or(Some(self.blend), |mode| Blend::from_mode(i64::from(mode)));
        let programmed = requested.filter(|blend| {
            matches!(
                blend,
                Blend::Normal
                    | Blend::Add
                    | Blend::Subtract
                    | Blend::Multiply
                    | Blend::Screen
                    | Blend::Lighten
                    | Blend::Darken
                    | Blend::Exclusion
            )
        });
        // Drapri 0x40d8e7–0x40d942 keeps the device configuration for other
        // mode numbers. The diffuse vertex color still follows the new draw.
        if let Some(mode) = programmed {
            device.mode.set(Some(mode));
        }
        let blend = device.mode.get();
        let opacity = f64::from(self.opacity.min(255)) / 255.0;
        let (rgb, alpha) = if programmed.is_some() || matches!(self.mode, Some(98 | 100)) {
            (opacity, opacity)
        } else {
            (0.0, 1.0)
        };
        let diffuse = (!shader).then_some(Diffuse {
            rgb,
            alpha,
            companion_bound: programmed.is_some(),
        });
        let version = self.version;
        // These states can modify the destination even in transparent padding.
        let padded = padded || matches!(blend, None | Some(Blend::Multiply | Blend::Darken));
        self.raster(target, source, padded, shade, |dst, color| {
            paint_readback(dst, color, blend, version, diffuse);
        });
    }

    fn raster(
        self,
        target: &mut Pixels,
        source: TextureTiles<'_>,
        padded: bool,
        mut shade: impl FnMut(TextureSample, [u8; 4]) -> [u8; 4],
        compose: impl Fn(&mut Pixel<u8>, [u8; 4]),
    ) {
        if self.version == 500 && self.transform.rotation == [0.0; 3] {
            self.raster_500(target, source, padded, shade, compose);
            return;
        }
        let geometry = Geometry::new(self.transform, self.origin);
        let tiles = source.axes;
        let [x_end, y_end] = tiles.map(|axis| {
            if padded {
                (axis.last + axis.tail) as f64
            } else {
                axis.extent
            }
        });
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
                let sample = TextureSample {
                    axes: std::array::from_fn(|axis| {
                        tiles[axis].sample(axes[axis], geometry.base[axis], geometry.scale[axis])
                    }),
                    columns: tiles[0].count(),
                };
                let color = shade(sample, sample.read(source.bitmap));
                compose(target.get_pixel_mut(x as u32, y as u32), color);
            }
        }
    }

    fn raster_500(
        self,
        target: &mut Pixels,
        source: TextureTiles<'_>,
        padded: bool,
        mut shade: impl FnMut(TextureSample, [u8; 4]) -> [u8; 4],
        compose: impl Fn(&mut Pixel<u8>, [u8; 4]),
    ) {
        let tiles = source.axes;
        let p = Precision::main_thread(self.version);
        let edges = |axis: AxisTiles, position, scale| {
            let scale = p.coordinate(scale);
            let mut start = p.sub(p.coordinate(position), 0.5);
            (0..axis.count())
                .map(|index| {
                    let span = axis.span(index);
                    let end = p.add(start, p.div(p.mul(span as f64, scale), 100.0));
                    let edge = (start, end);
                    start = end;
                    edge
                })
                .collect::<Vec<_>>()
        };
        // Vertex preparation is on the main thread. GPU interpolation below
        // is a different arithmetic domain and must not call the PC24 kernel.
        let xs = edges(tiles[0], self.transform.position.0, self.transform.scale.0);
        let ys = edges(tiles[1], self.transform.position.1, self.transform.scale.1);
        for (iy, &(top, bottom)) in ys.iter().enumerate() {
            for (ix, &(left, right)) in xs.iter().enumerate() {
                let span = [tiles[0].span(ix as i64), tiles[1].span(iy as i64)];
                let geometry = Geometry::rectangle([left, top], [right, bottom], span, self.origin);
                let extent = [tiles[0].cap * ix as i64, tiles[1].cap * iy as i64];
                let visible = std::array::from_fn::<_, 2, _>(|axis| {
                    if padded {
                        span[axis] as f64
                    } else {
                        (tiles[axis].extent - extent[axis] as f64).min(span[axis] as f64)
                    }
                });
                let clip = geometry
                    .bounds(visible[0], visible[1])
                    .intersect(self.clip)
                    .intersect(Rect::image(target));
                for y in clip.top..clip.bottom {
                    for x in clip.left..clip.right {
                        let axes = geometry.source(x as f64, y as f64);
                        if !(0.0..visible[0]).contains(&axes[0])
                            || !(0.0..visible[1]).contains(&axes[1])
                        {
                            continue;
                        }
                        let sample = TextureSample {
                            // 500 writes uncorrected 0..1 UV endpoints.
                            axes: std::array::from_fn(|axis| {
                                tiles[axis].sample_uv(
                                    [ix, iy][axis] as i64,
                                    axes[axis] / span[axis] as f64,
                                )
                            }),
                            columns: tiles[0].count(),
                        };
                        compose(
                            target.get_pixel_mut(x as u32, y as u32),
                            shade(sample, sample.read(source.bitmap)),
                        );
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Diffuse {
    rgb: f64,
    alpha: f64,
    companion_bound: bool,
}

fn paint_readback(
    dst: &mut Pixel<u8>,
    src: [u8; 4],
    blend: Option<Blend>,
    version: u32,
    diffuse: Option<Diffuse>,
) {
    let mut fragment = src.map(|channel| f64::from(channel) / 255.0);
    if let Some(diffuse) = diffuse {
        // The initial alpha stage selects the texture. A configured mode
        // modulates it with vertex alpha, even if a later mode inherits it.
        if blend.is_some() {
            fragment[3] *= diffuse.alpha;
        }
        let alpha = fragment[3];
        if !matches!(blend, Some(Blend::Normal | Blend::Add)) {
            for channel in &mut fragment[..3] {
                *channel *= diffuse.rgb;
                *channel = match blend {
                    Some(Blend::Darken) => *channel * alpha + 1.0 - alpha,
                    // The companion-texture stage has no color input after an
                    // unprogrammed mode has cleared sampler 1 (0x40f380).
                    Some(Blend::Multiply) if diffuse.companion_bound => {
                        *channel * alpha + 1.0 - alpha
                    }
                    Some(Blend::Screen) if diffuse.companion_bound => *channel * alpha,
                    _ => *channel,
                };
            }
        }
    }
    let alpha = fragment[3];
    for (destination, source) in dst.0.iter_mut().zip(fragment) {
        let target = f64::from(*destination) / 255.0;
        let channel = match blend {
            None => source,
            Some(Blend::Normal) => source * alpha + target * (1.0 - alpha),
            Some(Blend::Add) => source * alpha + target,
            // The 500 device sets ONE, INVSRCCOLOR, REVSUBTRACT.
            Some(Blend::Subtract) if version == 500 => target * (1.0 - source) - source,
            Some(Blend::Subtract) => target - source * alpha,
            Some(Blend::Multiply) => target * source,
            Some(Blend::Screen) => source * (1.0 - target) + target,
            Some(Blend::Lighten) => source.max(target),
            Some(Blend::Darken) => source.min(target),
            Some(Blend::Exclusion) => source * (1.0 - target) + target * (1.0 - source),
            _ => unreachable!(),
        };
        *destination = (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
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
    fn rectangle(start: [f64; 2], end: [f64; 2], span: [i64; 2], origin: (i64, i64)) -> Self {
        let scale = std::array::from_fn(|i| (end[i] - start[i]) / span[i] as f64);
        Self {
            base: start,
            scale,
            start: [start[0] + origin.0 as f64, start[1] + origin.1 as f64],
            horizontal: [scale[0], 0.0],
            vertical: [0.0, scale[1]],
            determinant: scale[0] * scale[1],
        }
    }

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

#[derive(Clone, Copy)]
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
        let index = source as i64 / self.cap;
        let tile = index * self.cap;
        let span = self.span(index);
        // The vertex adds one quarter of the signed 16.16 screen-coordinate
        // remainder to its texture-coordinate endpoint (0x40d49b–0x40d51b).
        let correction = |edge: i64| ((base + edge as f64 * scale) * 65536.0).trunc() % 65536.0;
        let left = correction(tile);
        let right = correction(tile + span);
        let t = (source - tile as f64) / span as f64;
        let correction = (left + (right - left) * t) / 262144.0;
        let position = source + correction - 0.5;
        let normalized = (source - tile as f64 + correction) / span as f64;
        self.clamp_sample(index, normalized, position)
    }

    fn count(&self) -> i64 {
        self.last / self.cap + 1
    }

    fn span(&self, index: i64) -> i64 {
        if index * self.cap == self.last {
            self.tail
        } else {
            self.cap
        }
    }

    fn sample_uv(&self, index: i64, normalized: f64) -> AxisSample {
        let position = (index * self.cap) as f64 + normalized * self.span(index) as f64 - 0.5;
        self.clamp_sample(index, normalized, position)
    }

    fn clamp_sample(&self, index: i64, normalized: f64, position: f64) -> AxisSample {
        let tile = index * self.cap;
        let floor = position.floor();
        let clamp = |pixel: i64| pixel.clamp(tile, tile + self.span(index) - 1);
        AxisSample {
            low: clamp(floor as i64),
            high: clamp(floor as i64 + 1),
            fraction: position - floor,
            index,
            normalized,
        }
    }
}

#[derive(Clone, Copy)]
struct AxisSample {
    low: i64,
    high: i64,
    fraction: f64,
    index: i64,
    normalized: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct TextureSample {
    axes: [AxisSample; 2],
    columns: i64,
}

impl TextureSample {
    fn read(self, source: &Bitmap) -> [u8; 4] {
        read_texels(source, self.axes)
    }
}

pub(crate) struct TextureTiles<'a> {
    bitmap: &'a Bitmap,
    axes: [AxisTiles; 2],
}

impl<'a> TextureTiles<'a> {
    pub(crate) const UNBOUND: [u8; 4] = [0, 0, 0, 255];

    pub(crate) fn new(bitmap: &'a Bitmap) -> Option<Self> {
        let (width, height) = bitmap.size();
        if width == 0 || height == 0 {
            return None;
        }
        // The X uploader expands the first narrow tile to 512. Y uses
        // the power-of-two size table even for the first tile.
        let axes = [
            AxisTiles::new(width, 512, 512),
            AxisTiles::new(height, 256, 16),
        ];
        Some(Self { bitmap, axes })
    }

    /// Both D3D samplers read t0. The native draw binds the same flat tile
    /// index in either bitmap (Drapri 0x40d1df–0x40d204 and 0x40d8cf).
    pub(crate) fn read(&self, sample: TextureSample) -> [u8; 4] {
        let index = sample.axes[0].index + sample.axes[1].index * sample.columns;
        let columns = self.axes[0].count();
        let coordinates = [index % columns, index / columns];
        if coordinates[1] >= self.axes[1].count() {
            return Self::UNBOUND;
        }
        let axes = std::array::from_fn(|axis| {
            self.axes[axis].sample_uv(coordinates[axis], sample.axes[axis].normalized)
        });
        read_texels(self.bitmap, axes)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum TextureInput<'a> {
    Bitmap(&'a Bitmap),
    Unbound,
}

impl<'a> TextureInput<'a> {
    pub(crate) fn bitmap(self) -> Option<&'a Bitmap> {
        match self {
            Self::Bitmap(bitmap) => Some(bitmap),
            Self::Unbound => None,
        }
    }

    pub(crate) fn tiles(self) -> Option<TextureTiles<'a>> {
        self.bitmap().and_then(TextureTiles::new)
    }
}

fn read_texels(source: &Bitmap, [x, y]: [AxisSample; 2]) -> [u8; 4] {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_500_interpolates_the_measured_pc24_vertices_without_uv_correction() {
        let source = Bitmap::solid(512, 256, [71, 113, 197, 255]).unwrap();
        let mut target = surface(1, 1, [0; 4]).unwrap();
        let mut uv = None;
        TextureDraw {
            version: 500,
            mode: None,
            transform: TextureTransform {
                position: (25, -33),
                scale: (10234, 9876),
                ..TextureTransform::default()
            },
            origin: (0, 0),
            clip: Rect::new(0, 0, 1, 1),
            opacity: 255,
            blend: Blend::Normal,
        }
        .draw_shaded_on(
            &mut target,
            &source,
            &TextureDevice::default(),
            (false, false),
            |sample, color| {
                uv = Some(sample.axes.map(|axis| axis.normalized));
                color
            },
        );
        // Both 500 builds, 0x4085f3..0x4086c7: the first quad's XY values.
        let expected = [
            0.25 / (523.730_773_925_781_2 + 0.25),
            0.830_000_042_915_344_2 / (251.995_605_468_75 + 0.830_000_042_915_344_2),
        ];
        for (actual, expected) in uv.unwrap().into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-16);
        }
    }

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
            version: 555,
            mode: None,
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
        // Over a transparent D3D target the four filtered channels are
        // then weighted by the filtered alpha, 175/255.
        assert_eq!(target.get_pixel(3, 3).0, [72, 45, 36, 120]);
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
            version: 555,
            mode: None,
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
            version: 555,
            mode: None,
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
        draw.draw_shaded_on(
            &mut clear,
            &source,
            &TextureDevice::default(),
            (false, true),
            |sample, mut color| {
                assert_eq!(sample.read(&source), color);
                color[3] = 102;
                color
            },
        );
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

    #[test]
    fn readback_uses_each_fixed_function_blend_for_rgb_and_alpha() {
        let source = Bitmap::solid(1, 1, [108, 173, 229, 153]).unwrap();
        let mut results = Vec::new();
        // The native fragment alpha is (153 / 255) * (170 / 255) = 2/5.
        // MODE 1 selects the sampled RGB. The other modes multiply it by
        // diffuse A. MODEs 3 and 7 blend that color with white by 2/5.
        for blend in [
            Blend::Add,
            Blend::Subtract,
            Blend::Multiply,
            Blend::Screen,
            Blend::Lighten,
            Blend::Darken,
            Blend::Exclusion,
        ] {
            let mut target = surface(1, 1, [197, 58, 107, 131]).unwrap();
            TextureDraw {
                version: 555,
                mode: None,
                transform: TextureTransform {
                    position: (50, 50),
                    ..TextureTransform::default()
                },
                origin: (0, 0),
                clip: Rect::new(0, 0, 1, 1),
                opacity: 170,
                blend,
            }
            .readback(&mut target, &source);
            results.push(target.get_pixel(0, 0).0);
        }
        assert_eq!(
            results,
            [
                [240, 127, 199, 172],
                [168, 12, 46, 90],
                [140, 45, 90, 52],
                [204, 94, 142, 181],
                [197, 115, 153, 131],
                [182, 58, 107, 102],
                [158, 121, 132, 128],
            ]
        );
    }

    #[test]
    fn euphoria_subtract_readback_uses_inverse_source_color() {
        let source = Bitmap::solid(1, 1, [108, 173, 229, 153]).unwrap();
        let mut target = surface(1, 1, [197, 58, 107, 131]).unwrap();
        TextureDraw {
            version: 500,
            mode: None,
            transform: TextureTransform {
                position: (50, 50),
                ..TextureTransform::default()
            },
            origin: (0, 0),
            clip: Rect::new(0, 0, 1, 1),
            opacity: 170,
            blend: Blend::Subtract,
        }
        .readback(&mut target, &source);
        // 0x409ae5/0x409aff/0x409b18 set ONE, INVSRCCOLOR and REVSUBTRACT.
        // Red is 197 * (255 - 72) / 255 - 72 ≈ 69. All other channels clip below zero.
        assert_eq!(target.get_pixel(0, 0).0, [69, 0, 0, 0]);
    }

    #[test]
    fn unprogrammed_texture_mode_inherits_the_device_blend_and_stages() {
        let source = Bitmap::solid(1, 1, [108, 173, 229, 153]).unwrap();
        let draw = TextureDraw {
            version: 555,
            mode: Some(8),
            transform: TextureTransform {
                position: (50, 50),
                ..TextureTransform::default()
            },
            origin: (0, 0),
            clip: Rect::new(0, 0, 1, 1),
            opacity: 170,
            blend: Blend::Difference,
        };
        let device = TextureDevice::default();
        let mut target = surface(1, 1, [197, 58, 107, 131]).unwrap();
        draw.readback_on(&mut target, &source, &device);
        // Initial MODULATE uses black diffuse for RGB. SELECTARG1 picks
        // texture alpha. ONE/ZERO/ADD then stores the fragment unchanged.
        assert_eq!(target.get_pixel(0, 0).0, [0, 0, 0, 153]);

        TextureDraw {
            mode: Some(2),
            ..draw
        }
        .draw_on(&mut target, &source, &device);
        let mut target = surface(1, 1, [197, 58, 107, 131]).unwrap();
        draw.readback_on(&mut target, &source, &device);
        // MODE 2 left its subtract state active. MODE 8 changed diffuse
        // to black with alpha 255, so RGB holds and alpha loses (153/255)^2.
        assert_eq!(target.get_pixel(0, 0).0, [197, 58, 107, 39]);

        for mode in [98, 100] {
            let mut target = surface(1, 1, [197, 58, 107, 131]).unwrap();
            TextureDraw {
                mode: Some(mode),
                ..draw
            }
            .readback_on(&mut target, &source, &device);
            // The two internal modes keep the ordinary alpha-derived diffuse.
            assert_eq!(target.get_pixel(0, 0).0, [168, 12, 46, 90]);
        }
    }

    #[test]
    fn inherited_stage_distinguishes_an_unbound_texture_from_the_factor() {
        let source = Bitmap::solid(1, 1, [108, 173, 229, 153]).unwrap();
        for (previous_mode, expected) in [(3, [0, 0, 0, 79]), (7, [102, 58, 102, 131])] {
            let draw = TextureDraw {
                version: 555,
                mode: Some(previous_mode),
                transform: TextureTransform {
                    position: (50, 50),
                    ..TextureTransform::default()
                },
                origin: (0, 0),
                clip: Rect::new(0, 0, 1, 1),
                opacity: 170,
                blend: Blend::Normal,
            };
            let device = TextureDevice::default();
            let mut target = surface(1, 1, [0; 4]).unwrap();
            draw.draw_on(&mut target, &source, &device);
            target.put_pixel(0, 0, Pixel([197, 58, 107, 131]));
            TextureDraw {
                mode: Some(4),
                opacity: 0,
                ..draw
            }
            .readback_on(&mut target, &source, &device);
            // MODE 4 emits diffuse alpha 255 even with layer A=0. At MODE
            // 3's second stage the old texture binding is gone, leaving a
            // black RGB source. MODE 7 still sees its constant white factor.
            assert_eq!(target.get_pixel(0, 0).0, expected);
        }
    }

    #[test]
    fn multiply_and_darken_affect_target_alpha_in_transparent_tile_padding() {
        let source = Bitmap::solid(1, 1, [108, 173, 229, 153]).unwrap();
        for blend in [Blend::Multiply, Blend::Darken] {
            let mut target = surface(1, 8, [197, 58, 107, 131]).unwrap();
            TextureDraw {
                version: 555,
                mode: None,
                transform: TextureTransform {
                    position: (50, 50),
                    ..TextureTransform::default()
                },
                origin: (0, 0),
                clip: Rect::new(0, 0, 1, 8),
                opacity: 256,
                blend,
            }
            .readback(&mut target, &source);
            // The quad covers the 16-texel Y tile. At y=7 both bilinear
            // taps are transparent padding. The white stage makes RGB 1
            // and leaves alpha 0 for D3DBLEND_DESTCOLOR or D3DBLENDOP_MIN.
            assert_eq!(target.get_pixel(0, 7).0, [197, 58, 107, 0]);
        }
    }

    #[test]
    fn raster_retains_column_and_row_clamp_at_tile_seams() {
        let source = Bitmap::from(Pixels::from_fn(516, 260, |x, y| {
            Pixel([
                if x >= 512 { 220 } else { 20 },
                if y >= 256 { 201 } else { 41 },
                83,
                255,
            ])
        }));
        let mut target = surface(513, 257, [0; 4]).unwrap();
        TextureDraw {
            version: 555,
            mode: None,
            transform: TextureTransform {
                position: (25, 25),
                ..TextureTransform::default()
            },
            origin: (0, 0),
            clip: Rect::new(512, 256, 1, 1),
            opacity: 256,
            blend: Blend::Normal,
        }
        .draw(&mut target, &source);
        // Device CLAMP in the new tile keeps both taps at its first texel.
        assert_eq!(target.get_pixel(512, 256).0, [220, 201, 83, 255]);
    }

    #[test]
    fn raster_keeps_512_wide_first_tile_for_a_narrow_bitmap() {
        let source = Bitmap::from(Pixels::from_fn(5, 1, |x, _| {
            Pixel([if x == 2 { 233 } else { 0 }, 57, 89, 255])
        }));
        let mut target = surface(5, 1, [0; 4]).unwrap();
        TextureDraw {
            version: 555,
            mode: None,
            transform: TextureTransform {
                position: (75, 50),
                scale: (10_400, 10_000),
                ..TextureTransform::default()
            },
            origin: (0, 0),
            clip: Rect::new(0, 0, 5, 1),
            opacity: 256,
            blend: Blend::Normal,
        }
        .draw(&mut target, &source);
        // Edge x=2 maps to texture x≈1.2456, after the 512-wide tile's UV correction.
        assert_eq!(target.get_pixel(2, 0).0, [57, 57, 89, 255]);
    }

    #[test]
    fn fixed_texel_remainders_truncate_before_taking_the_signed_fraction() {
        let sample = AxisTiles::new(5, 512, 512).sample(1.25, -0.50001, 1.0);
        // Truncating the 16.16 corners gives signed residues -32768 and 32767.
        // Interpolate their quarter-texel correction at 5/2048 of the span.
        assert_eq!(sample.fraction, 5.0 / 8.0 + 327_675.0 / 536_870_912.0);
    }

    #[test]
    fn copying_an_equal_size_snapshot_reuses_backing_until_pixel_writes() {
        let mut source = Bitmap::from(Pixels::from_pixel(5, 3, Pixel([27, 83, 159, 211])));
        let texture = Texture::copy_from(&source, (5, 3)).unwrap();
        let Bitmap::Image {
            pixels: source_backing,
            ..
        } = &source
        else {
            panic!()
        };
        let Bitmap::Image {
            pixels: texture_backing,
            ..
        } = texture.bitmap()
        else {
            panic!()
        };
        assert!(std::sync::Arc::ptr_eq(source_backing, texture_backing));
        source.pixels_mut().unwrap().put_pixel(4, 1, Pixel([1; 4]));
        assert_eq!(texture.bitmap().pixel((4, 1)), Some([27, 83, 159, 211]));
    }

    #[test]
    fn an_invisible_texture_does_not_execute_a_pixel_shader() {
        let source = Bitmap::solid(1, 1, [108, 173, 229, 153]).unwrap();
        let mut target = surface(1, 1, [197, 58, 107, 131]).unwrap();
        TextureDraw {
            version: 555,
            mode: None,
            transform: TextureTransform {
                position: (50, 50),
                ..TextureTransform::default()
            },
            origin: (0, 0),
            clip: Rect::new(0, 0, 1, 1),
            opacity: 0,
            blend: Blend::Normal,
        }
        .draw_shaded_on(
            &mut target,
            &source,
            &TextureDevice::default(),
            (false, false),
            |_, _| panic!("invisible texture reached the shader"),
        );
        assert_eq!(target.get_pixel(0, 0).0, [197, 58, 107, 131]);
    }
}
