use std::io;

use super::{VideoFrame, bits::invalid, bt601_limited_rgb};

/// Upper bound for decoder work and PCM together. Native codec allocations are
/// outside this owned-storage cap; the four output pictures have their own.
pub const PLAYBACK_BYTES: usize = 64 * 1024 * 1024;
const INPUT_BYTES: usize = 2 * 8 * 1024 * 1024 + 1024 * 1024;
// Queued PCM, one decoder block, the resampling kernel and bounded headers.
const AUDIO_BYTES: usize = 3 * 1024 * 1024 + 256 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct PlaybackStorage {
    pub bytes: usize,
}

impl PlaybackStorage {
    /// MPEG retains two references and two lookahead/work pictures, the player
    /// three to make again for another window size, all including macroblock
    /// padding and coverage bits. The input allowance includes unit growth.
    pub fn new(source: (u32, u32)) -> io::Result<Self> {
        let calculate = || {
            let (w, h) = (
                usize::try_from(source.0).ok()?,
                usize::try_from(source.1).ok()?,
            );
            if w == 0 || h == 0 {
                return None;
            }
            let stride = w.checked_add(15)? / 16 * 16;
            let rows = h.checked_add(15)? / 16 * 16;
            let pixels = stride.checked_mul(rows)?;
            let picture = pixels.checked_add(pixels / 2)?.checked_add(pixels / 256)?;
            INPUT_BYTES
                .checked_add(AUDIO_BYTES)?
                .checked_add(picture.checked_mul(7)?)?
                .checked_add(w.checked_mul(4)?)
        };
        let bytes = calculate()
            .filter(|&n| n <= PLAYBACK_BYTES)
            .ok_or_else(|| invalid("movie playback storage exceeds 64 MiB"))?;
        Ok(Self { bytes })
    }
}

/// Four surfaces exist at a time: two queued, one being converted and one
/// displayed. A 3840x2160 window gets its own pixels, 127 MiB for all four.
const SURFACE_PIXELS: u64 = 3840 * 2160;
const SURFACE_SIDE: u32 = 16384;

/// The size a picture is made at for this window size. The window stretches a
/// smaller one, so a screen or a script of any size does not refuse a movie.
pub fn surface_size((width, height): (u32, u32)) -> (u32, u32) {
    let (width, height) = (width.clamp(1, SURFACE_SIDE), height.clamp(1, SURFACE_SIDE));
    let pixels = u64::from(width) * u64::from(height);
    if pixels <= SURFACE_PIXELS {
        return (width, height);
    }
    let scale = (SURFACE_PIXELS as f64 / pixels as f64).sqrt();
    let scaled = |side: u32| (f64::from(side) * scale) as u32;
    (scaled(width), scaled(height))
}

/// Top-down BGRA, ready for a window to retain by shared ownership. Conversion
/// and bilinear RGB scaling run on the decoder worker, never the window.
#[derive(Debug)]
pub struct MovieSurface {
    pub size: (u32, u32),
    pub bgra: Vec<u8>,
}

impl MovieSurface {
    pub fn convert(frame: &VideoFrame, size: (u32, u32)) -> io::Result<Self> {
        PlaybackStorage::new((frame.width, frame.height))?;
        if size != surface_size(size) {
            return Err(invalid("movie surface exceeds its size bound"));
        }
        let (w, h) = (frame.width as usize, frame.height as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let valid = |bytes: &[u8], stride: usize, width: usize, height: usize| {
            stride >= width
                && height
                    .checked_sub(1)
                    .and_then(|n| n.checked_mul(stride))
                    .and_then(|n| n.checked_add(width))
                    .is_some_and(|n| n <= bytes.len())
        };
        if !valid(&frame.y, frame.stride, w, h)
            || !valid(&frame.cb, frame.chroma_stride, cw, ch)
            || !valid(&frame.cr, frame.chroma_stride, cw, ch)
        {
            return Err(invalid("movie plane does not contain its visible rows"));
        }
        let (out_w, out_h) = (size.0 as usize, size.1 as usize);
        let mut bgra = Vec::new();
        bgra.try_reserve_exact(out_w * out_h * 4)
            .map_err(io::Error::other)?;
        bgra.resize(out_w * out_h * 4, 0);
        if size == (frame.width, frame.height) {
            for y in 0..h {
                rgb_row(frame, y, &mut bgra[y * w * 4..][..w * 4]);
            }
            return Ok(Self { size, bgra });
        }
        let mut columns = Vec::new();
        columns.try_reserve_exact(out_w).map_err(io::Error::other)?;
        columns.extend((0..out_w).map(|x| coordinate(x, w, out_w)));
        let mut scratch = filled(w * 4, 0u8)?;
        let mut rows = [filled(out_w, [0u16; 3])?, filled(out_w, [0u16; 3])?];
        let mut cached = [None, None];
        for y in 0..out_h {
            let (top, fraction) = coordinate(y, h, out_h);
            let bottom = (top + 1).min(h - 1);
            let a = cached.iter().position(|&row| row == Some(top)).unwrap_or(0);
            let b = if top == bottom { a } else { 1 - a };
            for (slot, source_y) in [(a, top), (b, bottom)] {
                if cached[slot] == Some(source_y) {
                    continue;
                }
                rgb_row(frame, source_y, &mut scratch);
                for (pixel, &(left, fraction)) in rows[slot].iter_mut().zip(&columns) {
                    let right = (left + 1).min(w - 1);
                    let left = &scratch[left * 4..][..4];
                    let right = &scratch[right * 4..][..4];
                    for (channel, out) in pixel.iter_mut().enumerate() {
                        *out = (u32::from(left[channel]) * (256 - fraction)
                            + u32::from(right[channel]) * fraction)
                            as u16;
                    }
                }
                cached[slot] = Some(source_y);
            }
            for ((pixel, top), bottom) in bgra[y * out_w * 4..][..out_w * 4]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(&rows[a])
                .zip(&rows[b])
            {
                for channel in 0..3 {
                    let sum = u32::from(top[channel]) * (256 - fraction)
                        + u32::from(bottom[channel]) * fraction;
                    pixel[channel] = ((sum + (1 << 15)) >> 16) as u8;
                }
                pixel[3] = 255;
            }
        }
        Ok(Self { size, bgra })
    }
}

fn filled<T: Clone>(length: usize, value: T) -> io::Result<Vec<T>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length).map_err(io::Error::other)?;
    bytes.resize(length, value);
    Ok(bytes)
}
fn coordinate(at: usize, source: usize, target: usize) -> (usize, u32) {
    let position = (((2 * at as u128 + 1) * source as u128 * 65536 / (2 * target as u128))
        .saturating_sub(32768))
    .min((source as u128 - 1) * 65536);
    // Rounded 8-bit weights keep two-axis error below one RGB code value.
    // Both products then fit u32, including the final rounding offset.
    (
        (position / 65536) as usize,
        ((position % 65536 + 128) >> 8) as u32,
    )
}
fn rgb_row(frame: &VideoFrame, y: usize, row: &mut [u8]) {
    let w = frame.width as usize;
    let cw = w.div_ceil(2);
    let luma = &frame.y[y * frame.stride..][..w];
    let cb = &frame.cb[y / 2 * frame.chroma_stride..][..cw];
    let cr = &frame.cr[y / 2 * frame.chroma_stride..][..cw];
    // Each pair shares its chroma products; all coefficients stay in the
    // decoder's single bt601_limited_rgb conversion boundary.
    for (x, pair) in luma.as_chunks::<2>().0.iter().enumerate() {
        let [r0, g0, b0] = bt601_limited_rgb(pair[0], cb[x], cr[x]);
        let [r1, g1, b1] = bt601_limited_rgb(pair[1], cb[x], cr[x]);
        row[x * 8..][..8].copy_from_slice(&[b0, g0, r0, 255, b1, g1, r1, 255]);
    }
    if !w.is_multiple_of(2) {
        let [r, g, b] = bt601_limited_rgb(luma[w - 1], cb[cw - 1], cr[cw - 1]);
        row[(w - 1) * 4..].copy_from_slice(&[b, g, r, 255]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movie::{FrameTiming, VideoFormat};

    fn frame() -> VideoFrame {
        VideoFrame {
            width: 5,
            height: 3,
            stride: 8,
            chroma_stride: 4,
            y: (0..24).map(|x| (x * 11) as u8).collect(),
            cb: vec![0, 70, 255, 19, 150, 33, 200, 27],
            cr: vec![255, 200, 0, 29, 70, 230, 80, 37],
            aspect_ratio_code: 1,
            frame_rate_code: 3,
            temporal_reference: 0,
            picture_type: 1,
            offset: 0,
            damaged: false,
            timing: FrameTiming::default(),
            format: VideoFormat::mpeg(5, 3, 1, 3).unwrap(),
            covered: vec![],
        }
    }

    #[test]
    fn movie_pixels_match_decoder_planes_and_the_color_boundary() {
        let frame = frame();
        for size in [(5, 3), (1, 1), (3, 2), (17, 13)] {
            let surface = MovieSurface::convert(&frame, size).unwrap();
            for y in 0..size.1 as usize {
                for x in 0..size.0 as usize {
                    let sx = ((x as f64 + 0.5) * 5.0 / f64::from(size.0) - 0.5).clamp(0.0, 4.0);
                    let sy = ((y as f64 + 0.5) * 3.0 / f64::from(size.1) - 0.5).clamp(0.0, 2.0);
                    let pixel = |x: usize, y: usize| {
                        bt601_limited_rgb(
                            frame.y[y * 8 + x],
                            frame.cb[y / 2 * 4 + x / 2],
                            frame.cr[y / 2 * 4 + x / 2],
                        )
                    };
                    let (left, top) = (sx.floor() as usize, sy.floor() as usize);
                    let corners = [
                        pixel(left, top),
                        pixel((left + 1).min(4), top),
                        pixel(left, (top + 1).min(2)),
                        pixel((left + 1).min(4), (top + 1).min(2)),
                    ];
                    let (fx, fy) = (sx.fract(), sy.fract());
                    let weights = [
                        (1.0 - fx) * (1.0 - fy),
                        fx * (1.0 - fy),
                        (1.0 - fx) * fy,
                        fx * fy,
                    ];
                    let expected: [u8; 3] = std::array::from_fn(|channel| {
                        corners
                            .iter()
                            .zip(weights)
                            .map(|(rgb, w)| f64::from(rgb[channel]) * w)
                            .sum::<f64>()
                            .round() as u8
                    });
                    let actual = &surface.bgra[(y * size.0 as usize + x) * 4..][..4];
                    for (got, expected) in actual[..3].iter().zip(expected.into_iter().rev()) {
                        assert!(
                            (i16::from(*got) - i16::from(expected)).abs()
                                <= i16::from(size != (5, 3)),
                            "{size:?} ({x},{y}): {actual:?} expected {expected}"
                        );
                    }
                    assert_eq!(actual[3], 255);
                }
            }
        }
    }

    #[test]
    fn movie_storage_includes_padding_and_overflow() {
        let budget = PlaybackStorage::new((1920, 1080)).unwrap();
        let pixels = 1920 * 1088;
        assert_eq!(
            budget.bytes,
            INPUT_BYTES + AUDIO_BYTES + 7 * (pixels * 3 / 2 + pixels / 256) + 1920 * 4
        );
        assert!(budget.bytes <= PLAYBACK_BYTES);
        for size in [(0, 1), (1, 0), (4095, 4095), (u32::MAX, u32::MAX)] {
            assert!(PlaybackStorage::new(size).is_err());
        }
        let mut low = 1;
        let mut high = 4096;
        while high - low > 1 {
            let middle = (low + high) / 2;
            if PlaybackStorage::new((middle, middle)).is_ok() {
                low = middle;
            } else {
                high = middle;
            }
        }
        assert!(PlaybackStorage::new((low, low)).is_ok());
        assert!(PlaybackStorage::new((low + 1, low + 1)).is_err());
    }

    #[test]
    fn every_window_size_has_a_bounded_surface_of_the_same_shape() {
        for size in [
            (1, 1),
            (800, 600),
            (2560, 1440),
            (3840, 2160),
            (2160, 3840),
            (16384, 1),
        ] {
            assert_eq!(surface_size(size), size);
        }
        assert_eq!(surface_size((0, 0)), (1, 1));
        assert_eq!(surface_size((7680, 4320)), (3840, 2160));
        assert_eq!(surface_size((u32::MAX, 1)), (16384, 1));
        for size in [
            (3841, 2160),
            (5120, 2880),
            (16384, 507),
            (16384, 16384),
            (u32::MAX, u32::MAX),
        ] {
            let (w, h) = surface_size(size);
            assert!(u64::from(w) * u64::from(h) <= SURFACE_PIXELS, "{size:?}");
            assert!(
                u64::from(w + 1) * u64::from(h + 1) >= SURFACE_PIXELS,
                "{size:?}"
            );
            assert_eq!(surface_size((w, h)), (w, h));
        }
        assert!(MovieSurface::convert(&frame(), (3841, 2160)).is_err());
        assert!(MovieSurface::convert(&frame(), (0, 1)).is_err());
    }

    #[test]
    fn movie_conversion_rejects_short_or_overflowing_planes_before_allocation() {
        let mut frame = frame();
        frame.cr.truncate(6);
        assert!(MovieSurface::convert(&frame, (5, 3)).is_err());
        frame.chroma_stride = usize::MAX;
        assert!(MovieSurface::convert(&frame, (5, 3)).is_err());
        assert!(MovieSurface::convert(&frame, (u32::MAX, 1)).is_err());
    }

    #[test]
    #[ignore = "single-core release benchmark"]
    fn measure_movie_conversion_and_scaling() {
        use std::time::Instant;
        let mut frame = frame();
        frame.width = 1920;
        frame.height = 1080;
        frame.stride = 1920;
        frame.chroma_stride = 960;
        frame.y = (0..1920 * 1080).map(|i| (i * 17) as u8).collect();
        frame.cb = (0..960 * 540).map(|i| (i * 13) as u8).collect();
        frame.cr = (0..960 * 540).map(|i| (i * 7) as u8).collect();
        for size in [(1920, 1080), (1280, 720), (2560, 1440)] {
            let mut retained = std::collections::VecDeque::new();
            for _ in 0..4 {
                retained.push_back(MovieSurface::convert(&frame, size).unwrap());
            }
            let mut convert = || {
                retained.pop_front();
                retained.push_back(std::hint::black_box(
                    MovieSurface::convert(&frame, size).unwrap(),
                ));
            };
            for _ in 0..2000 {
                convert();
            }
            let mut times = Vec::new();
            let mut frames = Vec::with_capacity(1800);
            for _ in 0..9 {
                let started = Instant::now();
                for _ in 0..200 {
                    let begin = Instant::now();
                    convert();
                    frames.push(begin.elapsed().as_secs_f64() * 1000.0);
                }
                times.push(started.elapsed().as_secs_f64() * 1000.0 / 200.0);
            }
            times.sort_by(f64::total_cmp);
            frames.sort_by(f64::total_cmp);
            println!(
                "movie conversion source=1920x1080 target={}x{} round_median_ms={:.6} round_min_ms={:.6} round_max_ms={:.6} frame_p95_ms={:.6} frame_p99_ms={:.6} frame_max_ms={:.6} rounds=9 frames_per_round=200 warmup=2000 retained_surfaces=4 budget_bytes={}",
                size.0,
                size.1,
                times[4],
                times[0],
                times[8],
                frames[frames.len() * 95 / 100],
                frames[frames.len() * 99 / 100],
                frames[frames.len() - 1],
                PlaybackStorage::new((1920, 1080)).unwrap().bytes
            );
        }
    }
}
