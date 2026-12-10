//! CPU presentation and Win32 input for the desktop host.

#[cfg(test)]
mod viewport_tests;

use std::time::{Duration, Instant};
#[cfg(any(windows, test))]
mod movie;

#[cfg(windows)]
#[allow(unsafe_code)]
mod audio;
#[cfg(windows)]
pub use audio::{WaveOut, raise_sound_thread};

#[cfg(windows)]
#[allow(unsafe_code)]
mod files;
#[cfg(windows)]
pub use files::same_file;

#[cfg(windows)]
#[allow(unsafe_code)]
mod paths;
#[cfg(windows)]
pub use paths::{ansi_path_equal, save_folder, system_folders};

#[cfg(windows)]
#[allow(unsafe_code)]
mod shell;
#[cfg(windows)]
pub use shell::{ShellTarget, shell_open};

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;
#[cfg(all(windows, any(test, feature = "testing")))]
pub use windows::testing;
#[cfg(windows)]
pub use windows::{
    DragMask, Gamepads, MenuBank, MenuItem, MovieWindow, Window, keyboard, messages,
    messages_but_input, processor_count, system_time,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Viewport {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Viewport {
    /// Native settings modes: 0 keeps the canvas size, 1 contains it, 2 covers
    /// the client and 3 stretches it. The display cap does not apply to cover.
    pub fn scaled(
        (width, height): (u32, u32),
        (client_w, client_h): (i32, i32),
        (limit_w, limit_h): (i32, i32),
        mode: u8,
    ) -> Option<Self> {
        if width == 0
            || height == 0
            || client_w <= 0
            || client_h <= 0
            || limit_w <= 0
            || limit_h <= 0
        {
            return None;
        }
        let (w, h) = (i64::from(width), i64::from(height));
        let (cw, ch) = (i64::from(client_w), i64::from(client_h));
        let (mut width, mut height) = match mode {
            0 => (w, h),
            3 => (cw, ch),
            _ => {
                let height_axis = if mode == 2 {
                    ch * w > cw * h
                } else {
                    ch * w <= cw * h
                };
                if height_axis {
                    (ch * w / h, ch)
                } else {
                    (cw, cw * h / w)
                }
            }
        };
        if mode != 2 && (width > i64::from(limit_w) || height > i64::from(limit_h)) {
            width = i64::from(limit_w);
            height = i64::from(limit_h);
        }
        let width = i32::try_from(width.max(1)).ok()?;
        let height = i32::try_from(height.max(1)).ok()?;
        Some(Self {
            x: (client_w - width) / 2,
            y: (client_h - height) / 2,
            width,
            height,
        })
    }

    /// Fits the logical canvas into a client rectangle, preserving its aspect ratio.
    pub fn fit((width, height): (u32, u32), (client_w, client_h): (i32, i32)) -> Option<Self> {
        let (w, h) = (i64::from(width), i64::from(height));
        if w == 0 || h == 0 || client_w <= 0 || client_h <= 0 {
            return None;
        }
        let (client_width, client_height) = (i64::from(client_w), i64::from(client_h));
        let (width, height) = if client_width * h <= client_height * w {
            (client_w, (client_width * h / w).max(1) as i32)
        } else {
            ((client_height * w / h).max(1) as i32, client_h)
        };
        Some(Self {
            x: (client_w - width) / 2,
            y: (client_h - height) / 2,
            width,
            height,
        })
    }

    /// The native conversion keeps only the low IMUL word before signed IDIV.
    pub fn point(self, (x, y): (i32, i32), (w, h): (u32, u32)) -> ((i64, i64), bool) {
        let x = scaled_coordinate(x.wrapping_sub(self.x), w, self.width);
        let y = scaled_coordinate(y.wrapping_sub(self.y), h, self.height);
        (
            (i64::from(x), i64::from(y)),
            (0..w as i32).contains(&x) && (0..h as i32).contains(&y),
        )
    }

    /// The second native outside flag includes the letterbox margins. Mouse
    /// button input uses this flag; CG hit tests use the canvas flag above.
    pub fn contains_client(self, (x, y): (i64, i64), (w, h): (u32, u32)) -> bool {
        let (x, y) = (x as i32, y as i32);
        if (0..w as i32).contains(&x) && (0..h as i32).contains(&y) {
            return true;
        }
        let dx = scaled_coordinate(self.x, w, self.width);
        let dy = scaled_coordinate(self.y, h, self.height);
        x >= dx.wrapping_neg()
            && x < (w as i32).wrapping_add(dx)
            && y >= dy.wrapping_neg()
            && y < (h as i32).wrapping_add(dy)
    }

    /// MOUSE writes a signed low-32-bit coordinate. Later versions add the
    /// offset before their wrapping IMUL/IDIV, even though reads subtract it.
    pub fn client_point(self, (x, y): (i64, i64), (w, h): (u32, u32), version: u32) -> (i32, i32) {
        let scale = |position: i64, logical: u32, physical: i32, offset: i32| {
            let position = position as i32;
            if version < 481 {
                return position;
            }
            let position = position.wrapping_add(offset);
            if version < 555 || logical == 0 {
                return position;
            }
            position
                .wrapping_mul(physical)
                .checked_div(logical as i32)
                .unwrap_or(i32::MIN)
        };
        (
            scale(x, w, self.width, self.x),
            scale(y, h, self.height, self.y),
        )
    }
}

fn scaled_coordinate(value: i32, logical: u32, physical: i32) -> i32 {
    if physical == 0 {
        value
    } else {
        value
            .wrapping_mul(logical as i32)
            .checked_div(physical)
            .unwrap_or(i32::MIN)
    }
}

/// The engine uses the integer millisecond part of a 16.16 period and
/// carries the fractional part into its next round.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameClock {
    due: Instant,
    fraction: u32,
    period: u32,
    skip: u32,
    skip_frame: bool,
}

impl FrameClock {
    pub fn new(now: Instant) -> Self {
        Self {
            due: now,
            fraction: 0,
            period: (1000 << 16) / 60,
            skip: 1,
            skip_frame: false,
        }
    }

    pub fn set_rate(&mut self, rate: i32) -> std::io::Result<()> {
        self.period = (i64::from(1000 << 16)
            .checked_div(i64::from(rate))
            .ok_or_else(|| std::io::Error::other("FPS SET cannot be zero"))?)
            as u32;
        Ok(())
    }

    pub fn set_skip(&mut self, skip: u32) {
        self.skip = skip;
    }

    pub fn skips_frame(&self) -> bool {
        self.skip_frame
    }

    pub fn rebase(&mut self, now: Instant) {
        self.due = now;
    }

    pub fn next(&mut self, now: Instant) -> Instant {
        let elapsed = if now >= self.due {
            now.duration_since(self.due).as_millis() as u32
        } else {
            0u32.wrapping_sub(self.due.duration_since(now).as_millis() as u32)
        };
        let period = self.fraction.wrapping_add(self.period);
        self.fraction = period & 0xffff;
        let whole = period >> 16;
        self.skip_frame = false;
        if elapsed < whole {
            self.due += Duration::from_millis(u64::from(whole));
            return self.due;
        }
        let lag = elapsed - whole;
        let lag = if lag >= 250 { 0 } else { lag };
        self.skip_frame = lag >= whole * 3 && self.skip & 1 != 0;
        self.due = now + Duration::from_millis(u64::from(lag));
        now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_letterboxed_client_positions_with_signed_truncation() {
        let logical = (800, 600);
        let viewport = Viewport::fit(logical, (2000, 1200)).unwrap();
        assert_eq!(viewport.point((1000, 600), logical), ((400, 300), true));
        assert_eq!(viewport.point((199, 0), logical), ((0, 0), true));
        assert_eq!(viewport.point((196, -5), logical), ((-2, -2), false));
        assert_eq!(viewport.point((1800, 1200), logical), ((800, 600), false));
        assert_eq!(viewport.client_point((400, 300), logical, 555), (1200, 600));
        assert!(Viewport::fit(logical, (0, 0)).is_none());
        let (point, canvas) = viewport.point((0, 0), logical);
        assert!(!canvas);
        assert!(viewport.contains_client(point, logical));
        let (point, _) = viewport.point((-2, 0), logical);
        assert!(!viewport.contains_client(point, logical));
    }

    #[test]
    fn the_client_area_includes_the_bars_on_all_four_sides() {
        let viewport = Viewport {
            x: 100,
            y: 50,
            width: 800,
            height: 600,
        };
        let inside = |x, y| viewport.contains_client((x, y), (800, 600));
        for (x, expected) in [(-101, false), (-100, true), (899, true), (900, false)] {
            assert_eq!(inside(x, 10), expected, "x {x}");
        }
        for (y, expected) in [(-51, false), (-50, true), (649, true), (650, false)] {
            assert_eq!(inside(10, y), expected, "y {y}");
        }
    }

    #[test]
    fn viewport_fit_divides_before_centering_without_resize_rounding() {
        assert_eq!(
            Viewport::fit((800, 600), (1001, 704)),
            Some(Viewport {
                x: 31,
                y: 0,
                width: 938,
                height: 704,
            })
        );
        assert_eq!(
            Viewport::fit((800, 600), (1001, 1000)),
            Some(Viewport {
                x: 0,
                y: 125,
                width: 1001,
                height: 750,
            })
        );
    }

    #[test]
    fn cursor_warps_use_each_versions_native_integer_units() {
        let port = Viewport {
            x: 20,
            y: 30,
            width: 1000,
            height: 700,
        };
        for version in [247, 290] {
            assert_eq!(port.client_point((7, -11), (800, 600), version), (7, -11));
        }
        for version in [481, 500] {
            assert_eq!(port.client_point((7, -11), (800, 600), version), (27, 19));
        }
        assert_eq!(port.client_point((7, -11), (800, 600), 555), (33, 22));
        assert_eq!(port.client_point((-21, -31), (800, 600), 555), (-1, -1));
        assert_eq!(
            port.client_point((0x1_0000_0001, 0), (800, 600), 247),
            (1, 0)
        );
    }

    #[test]
    fn cursor_warps_do_not_clamp_and_keep_wrapping_multiplication() {
        let port = Viewport {
            x: 0,
            y: 0,
            width: 1000,
            height: 600,
        };
        assert_eq!(port.client_point((801, -1), (800, 600), 555), (1001, -1));
        assert_eq!(
            port.client_point((i32::MAX as i64, 0), (800, 600), 555),
            (-1, 0)
        );
        assert_eq!(port.client_point((7, -11), (0, 0), 555), (7, -11));
    }

    #[test]
    fn sixty_hz_carries_the_fraction_and_rebases_after_a_long_stall() {
        let start = Instant::now();
        let mut clock = FrameClock::new(start);
        let mut now = start;
        for _ in 0..60 {
            let due = clock.next(now);
            assert!((16..=17).contains(&due.duration_since(now).as_millis()));
            now = due;
        }
        assert_eq!(now.duration_since(start), Duration::from_millis(999));
        let stalled = now + Duration::from_millis(300);
        assert_eq!(clock.next(stalled), stalled);
    }

    #[test]
    fn fps_set_preserves_pacing_fraction_and_uses_the_signed_low_word() {
        let start = Instant::now();
        let mut clock = FrameClock::new(start);
        let first = clock.next(start);
        clock.set_rate(40).unwrap();
        assert_eq!(clock.next(first) - first, Duration::from_millis(25));
        clock.set_rate(60).unwrap();
        let second = clock.due;
        assert_eq!(clock.next(second) - second, Duration::from_millis(17));
        clock.set_rate(-60).unwrap();
        let second = clock.due;
        assert_eq!(clock.next(second) - second, Duration::from_millis(65519));
        assert!(clock.set_rate(0).is_err());
        clock.set_rate(100_000_000).unwrap();
        let second = clock.due;
        assert_eq!(clock.next(second), second);
    }

    #[test]
    fn fps_skip_uses_the_low_bit_and_rebases_at_250_ms_of_lag() {
        let start = Instant::now();
        for (skip, elapsed, expected) in [
            (1, 99, false),
            (1, 100, true),
            (2, 100, false),
            (3, 100, true),
            (1, 274, true),
            (1, 275, false),
        ] {
            let mut clock = FrameClock::new(start);
            clock.set_rate(40).unwrap();
            clock.set_skip(skip);
            let now = start + Duration::from_millis(elapsed);
            assert_eq!(clock.next(now), now);
            assert_eq!(clock.skips_frame(), expected, "{skip} {elapsed}");
            assert_eq!(
                clock.due - now,
                Duration::from_millis(if elapsed < 275 { elapsed - 25 } else { 0 })
            );
            // The next frame is on time and drawn.
            clock.next(clock.due);
            assert!(!clock.skips_frame(), "{skip} {elapsed}");
        }
    }

    #[test]
    fn rebasing_starts_the_next_period_from_the_given_time() {
        let start = Instant::now();
        let mut clock = FrameClock::new(start);
        clock.set_rate(40).unwrap();
        let resumed = start + Duration::from_secs(5);
        clock.rebase(resumed);
        assert_eq!(clock.next(resumed), resumed + Duration::from_millis(25));
    }
}
