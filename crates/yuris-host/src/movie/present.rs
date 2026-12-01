use std::io;

use super::{VideoFrame, bits::invalid, bt601_limited_rgb};

/// Upper bound for decoder work, queued pictures, the displayed picture and
/// PCM together. Native codec allocations are outside this owned-storage cap.
pub const PLAYBACK_BYTES: usize = 64 * 1024 * 1024;
const INPUT_BYTES: usize = 2 * 8 * 1024 * 1024 + 1024 * 1024;
const AUDIO_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct PlaybackStorage {
    pub bytes: usize,
}

impl PlaybackStorage {
    /// Four BGRA surfaces: two queued, one being converted and one displayed.
    /// MPEG retains two references and two lookahead/work pictures, including macroblock
    /// padding and coverage bits. The input allowance includes unit growth.
    pub fn new(source: (u32, u32), target: (u32, u32)) -> io::Result<Self> {
        let calculate = || {
            let (w, h) = (
                usize::try_from(source.0).ok()?,
                usize::try_from(source.1).ok()?,
            );
            if w == 0 || h == 0 || target.0 == 0 || target.1 == 0 {
                return None;
            }
            let stride = w.checked_add(15)? / 16 * 16;
            let rows = h.checked_add(15)? / 16 * 16;
            let pixels = stride.checked_mul(rows)?;
            let picture = pixels.checked_add(pixels / 2)?.checked_add(pixels / 256)?;
            let surfaces = usize::try_from(target.0)
                .ok()?
                .checked_mul(usize::try_from(target.1).ok()?)?
                .checked_mul(16)?;
            INPUT_BYTES
                .checked_add(AUDIO_BYTES)?
                .checked_add(picture.checked_mul(4)?)?
                .checked_add(surfaces)?
                .checked_add(usize::try_from(target.0).ok()?.checked_mul(8)?)
        };
        let bytes = calculate()
            .filter(|&n| n <= PLAYBACK_BYTES)
            .ok_or_else(|| invalid("movie playback storage exceeds 64 MiB"))?;
        Ok(Self { bytes })
    }
}

/// Top-down BGRA, ready for a window to retain by shared ownership. Conversion
/// and nearest-sample scaling run on the decoder worker, never the window.
#[derive(Debug)]
pub struct MovieSurface {
    pub size: (u32, u32),
    pub bgra: Vec<u8>,
}

impl MovieSurface {
    pub fn convert(frame: &VideoFrame, size: (u32, u32)) -> io::Result<Self> {
        PlaybackStorage::new((frame.width, frame.height), size)?;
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
        let columns: Vec<_> = (0..out_w).map(|x| x * w / out_w).collect();
        let mut previous = None;
        for y in 0..out_h {
            let source_y = y * h / out_h;
            let (before, after) = bgra.split_at_mut(y * out_w * 4);
            let row = &mut after[..out_w * 4];
            if previous == Some(source_y) {
                row.copy_from_slice(&before[before.len() - row.len()..]);
                continue;
            }
            previous = Some(source_y);
            let luma = &frame.y[source_y * frame.stride..][..w];
            let cb = &frame.cb[source_y / 2 * frame.chroma_stride..][..cw];
            let cr = &frame.cr[source_y / 2 * frame.chroma_stride..][..cw];
            if out_w == w {
                // Adjacent luma samples share chroma. Keeping the pair in one
                // iteration also shares the conversion's chroma products.
                for (x, pair) in luma.as_chunks::<2>().0.iter().enumerate() {
                    let [r0, g0, b0] = bt601_limited_rgb(pair[0], cb[x], cr[x]);
                    let [r1, g1, b1] = bt601_limited_rgb(pair[1], cb[x], cr[x]);
                    row[x * 8..][..8].copy_from_slice(&[b0, g0, r0, 255, b1, g1, r1, 255]);
                }
                if !w.is_multiple_of(2) {
                    let [r, g, b] = bt601_limited_rgb(luma[w - 1], cb[cw - 1], cr[cw - 1]);
                    row[(w - 1) * 4..].copy_from_slice(&[b, g, r, 255]);
                }
                continue;
            }
            for (pixel, &x) in row.as_chunks_mut::<4>().0.iter_mut().zip(&columns) {
                let [r, g, b] = bt601_limited_rgb(luma[x], cb[x / 2], cr[x / 2]);
                *pixel = [b, g, r, 255];
            }
        }
        Ok(Self { size, bgra })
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
                    let (sx, sy) = (x * 5 / size.0 as usize, y * 3 / size.1 as usize);
                    let [r, g, b] = bt601_limited_rgb(
                        frame.y[sy * 8 + sx],
                        frame.cb[sy / 2 * 4 + sx / 2],
                        frame.cr[sy / 2 * 4 + sx / 2],
                    );
                    assert_eq!(
                        &surface.bgra[(y * size.0 as usize + x) * 4..][..4],
                        &[b, g, r, 255]
                    );
                }
            }
        }
    }

    #[test]
    fn movie_storage_includes_padding_all_output_slots_and_overflow() {
        let budget = PlaybackStorage::new((1920, 1080), (1920, 1080)).unwrap();
        let pixels = 1920 * 1088;
        assert_eq!(
            budget.bytes,
            INPUT_BYTES
                + AUDIO_BYTES
                + 4 * (pixels * 3 / 2 + pixels / 256)
                + 4 * 1920 * 1080 * 4
                + 1920 * 8
        );
        assert!(budget.bytes <= PLAYBACK_BYTES);
        for size in [(0, 1), (1, 0), (4095, 4095), (u32::MAX, u32::MAX)] {
            assert!(PlaybackStorage::new(size, size).is_err());
        }
        let mut low = 1;
        let mut high = 4096;
        while high - low > 1 {
            let middle = (low + high) / 2;
            if PlaybackStorage::new((middle, middle), (middle, middle)).is_ok() {
                low = middle;
            } else {
                high = middle;
            }
        }
        assert!(PlaybackStorage::new((low, low), (low, low)).is_ok());
        assert!(PlaybackStorage::new((low + 1, low + 1), (low + 1, low + 1)).is_err());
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
            if PlaybackStorage::new((1920, 1080), size).is_err() {
                continue;
            }
            for _ in 0..2000 {
                std::hint::black_box(MovieSurface::convert(&frame, size).unwrap());
            }
            let mut times = Vec::new();
            for _ in 0..9 {
                let started = Instant::now();
                for _ in 0..200 {
                    std::hint::black_box(MovieSurface::convert(&frame, size).unwrap());
                }
                times.push(started.elapsed().as_secs_f64() * 1000.0 / 200.0);
            }
            times.sort_by(f64::total_cmp);
            println!(
                "movie conversion source=1920x1080 target={}x{} median_ms={:.6} min_ms={:.6} max_ms={:.6} rounds=9 frames_per_round=200 warmup=2000 budget_bytes={}",
                size.0,
                size.1,
                times[4],
                times[0],
                times[8],
                PlaybackStorage::new((1920, 1080), size).unwrap().bytes
            );
        }
    }
}
