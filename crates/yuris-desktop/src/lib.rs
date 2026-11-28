//! CPU presentation and Win32 input for the desktop host.

use std::time::{Duration, Instant};

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;
#[cfg(all(windows, any(test, feature = "testing")))]
pub use windows::testing;
#[cfg(windows)]
pub use windows::{Window, keyboard, messages, system_time};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Viewport {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Viewport {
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

    /// The native cursor conversion uses signed integer division. Keep the
    /// viewport test separate, including where a negative fraction truncates to 0.
    pub fn point(self, (x, y): (i32, i32), (w, h): (u32, u32)) -> ((i64, i64), bool) {
        let dx = i64::from(x) - i64::from(self.x);
        let dy = i64::from(y) - i64::from(self.y);
        let inside =
            (0..i64::from(self.width)).contains(&dx) && (0..i64::from(self.height)).contains(&dy);
        let scale = |delta: i64, logical: u32, physical: i32| {
            if physical <= 0 {
                return delta;
            }
            let value = i128::from(delta) * i128::from(logical) / i128::from(physical);
            value.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
        };
        (
            (scale(dx, w, self.width), scale(dy, h, self.height)),
            inside,
        )
    }

    /// Picks the first client pixel that reads back as the logical position
    /// when the viewport is at least as large as the canvas.
    pub fn client_point(self, (x, y): (i64, i64), (w, h): (u32, u32)) -> (i32, i32) {
        let scale = |position: i64, logical: u32, physical: i32, offset: i32| {
            let index = position.clamp(0, i64::from(logical.saturating_sub(1))) as u64;
            let pixels = physical.max(1) as u64;
            let target = (index * pixels).div_ceil(u64::from(logical.max(1)));
            offset + target.min(pixels - 1) as i32
        };
        (
            scale(x, w, self.width, self.x),
            scale(y, h, self.height, self.y),
        )
    }
}

/// The engine uses the integer millisecond part of a 16.16 period and
/// carries the fractional part into its next round.
pub struct FrameClock {
    due: Instant,
    fraction: u32,
}

impl FrameClock {
    pub fn new(now: Instant) -> Self {
        Self {
            due: now,
            fraction: 0,
        }
    }

    pub fn next(&mut self, now: Instant) -> Instant {
        if now.saturating_duration_since(self.due) >= Duration::from_millis(250) {
            self.due = now;
        }
        const PERIOD: u32 = (1000 << 16) / 60;
        let elapsed = self.fraction + PERIOD;
        self.fraction = elapsed & 0xffff;
        self.due += Duration::from_millis(u64::from(elapsed >> 16));
        self.due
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
        assert_eq!(viewport.point((199, 0), logical), ((0, 0), false));
        assert_eq!(viewport.point((196, -5), logical), ((-2, -2), false));
        assert_eq!(viewport.point((1800, 1200), logical), ((800, 600), false));
        assert_eq!(viewport.client_point((400, 300), logical), (1000, 600));
        assert!(Viewport::fit(logical, (0, 0)).is_none());
    }

    #[test]
    fn cursor_warps_round_trip_every_logical_coordinate_when_upscaled() {
        let logical = (800, 600);
        for client in [(1000, 850), (1150, 750), (800, 600), (1600, 1200)] {
            let viewport = Viewport::fit(logical, client).unwrap();
            for x in 0..i64::from(logical.0) {
                assert_eq!(
                    viewport.point(viewport.client_point((x, 0), logical), logical),
                    ((x, 0), true),
                    "client {client:?}, logical x={x}",
                );
            }
            for y in 0..i64::from(logical.1) {
                assert_eq!(
                    viewport.point(viewport.client_point((0, y), logical), logical),
                    ((0, y), true),
                    "client {client:?}, logical y={y}",
                );
            }
        }
    }

    #[test]
    fn cursor_warps_keep_the_last_logical_coordinate_inside_a_smaller_viewport() {
        let logical = (800, 600);
        let viewport = Viewport::fit(logical, (500, 300)).unwrap();
        let right = viewport.x + viewport.width - 1;
        let bottom = viewport.y + viewport.height - 1;
        assert_eq!(viewport.client_point((799, 599), logical), (right, bottom));
        assert_eq!(viewport.point((right, bottom), logical), ((798, 598), true));
        // Positions outside the canvas stop at its edge.
        let viewport = Viewport::fit(logical, (1600, 1200)).unwrap();
        let edge = viewport.client_point((799, 0), logical);
        assert_eq!(viewport.client_point((i64::MAX, i64::MIN), logical), edge);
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
        assert!(clock.next(stalled) > stalled);
    }
}
