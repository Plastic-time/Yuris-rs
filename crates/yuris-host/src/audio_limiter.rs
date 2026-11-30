//! Keeps a live mix inside full scale without clipping it.

use std::collections::VecDeque;

/// Frames looked ahead, and by how many the output is late: 5 ms.
const AHEAD: usize = 220;
/// The highest peak that comes out. Some room is left below the system's own
/// limiter, since a later change of the sample rate can add a little.
const CEILING: f32 = 0.95;
/// The gain comes back by 1/e in 200 ms: 8820 frames.
const RELEASE: f64 = 1.0 / 8820.0;
/// Gains are summed as whole numbers, so that unity stays exactly one.
const ONE: u32 = 1 << 24;

/// Both sides get the same gain. It is down before a peak arrives, moves in
/// straight lines over the look-ahead, and is one while nothing is too loud.
pub struct Limiter {
    /// The frames that are not out yet.
    frames: VecDeque<[f32; 2]>,
    /// Where each gain that could still be the lowest of its window came
    /// from, and that gain. Rising.
    lowest: VecDeque<(u64, f32)>,
    at: u64,
    gain: f64,
    gains: VecDeque<u32>,
    sum: u64,
}

impl Default for Limiter {
    fn default() -> Self {
        Self {
            frames: VecDeque::from(vec![[0.0; 2]; AHEAD]),
            lowest: VecDeque::new(),
            at: 0,
            gain: 1.0,
            gains: VecDeque::from(vec![ONE; AHEAD]),
            sum: u64::from(ONE) * AHEAD as u64,
        }
    }
}

impl Limiter {
    pub fn apply(&mut self, frames: &mut [[f32; 2]]) {
        for frame in frames {
            let peak = frame[0].abs().max(frame[1].abs());
            let wanted = if peak > CEILING { CEILING / peak } else { 1.0 };
            while self.lowest.back().is_some_and(|&(_, gain)| gain >= wanted) {
                self.lowest.pop_back();
            }
            self.lowest.push_back((self.at, wanted));
            // This gain is averaged until the frame itself is out.
            if self.lowest[0].0 + (AHEAD as u64) < self.at {
                self.lowest.pop_front();
            }
            self.at += 1;
            let risen = self.gain + (1.0 - self.gain) * RELEASE;
            // Close enough to one, or it would never get there.
            let risen = if risen > 0.9999 { 1.0 } else { risen };
            self.gain = risen.min(f64::from(self.lowest[0].1));
            let gain = (self.gain * f64::from(ONE)) as u32;
            self.gains.push_back(gain);
            let old = self.gains.pop_front().unwrap();
            self.sum += u64::from(gain);
            self.sum -= u64::from(old);
            self.frames.push_back(*frame);
            *frame = self.frames.pop_front().unwrap();
            let gain = (self.sum as f64 / (f64::from(ONE) * AHEAD as f64)) as f32;
            *frame = frame.map(|sample| sample * gain);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(input: &[[f32; 2]], block: usize) -> Vec<[f32; 2]> {
        let mut limiter = Limiter::default();
        let mut out = input.to_vec();
        for block in out.chunks_mut(block) {
            limiter.apply(block);
        }
        out
    }
    fn tone(hz: f32, amplitude: f32, count: usize) -> Vec<[f32; 2]> {
        (0..count)
            .map(|at| {
                let x = (at as f32 * hz * std::f32::consts::TAU / 44100.0).sin() * amplitude;
                [x, x * -0.5]
            })
            .collect()
    }

    #[test]
    fn what_fits_comes_out_unchanged_and_late() {
        assert_eq!(AHEAD * 1000 / 44100, 4);
        for amplitude in [0.0, 0.3, 0.95] {
            let input = tone(441.0, amplitude, 5000);
            for block in [1, 219, 441, 5000] {
                let out = limit(&input, block);
                assert_eq!(out[..AHEAD], [[0.0; 2]; AHEAD]);
                assert_eq!(out[AHEAD..], input[..5000 - AHEAD]);
            }
        }
    }

    #[test]
    fn peaks_of_any_shape_stay_below_the_ceiling() {
        // A fixed pseudo-random walk between quiet and six times too loud.
        let mut seed = 1u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1 << 24) as f32
        };
        let mut input = Vec::new();
        for _ in 0..200 {
            let loud = random().powi(3) * 6.0;
            for _ in 0..(random() * 600.0) as usize {
                input.push([(random() * 2.0 - 1.0) * loud, (random() * 2.0 - 1.0) * loud]);
            }
            input.push([0.0, loud]);
        }
        let out = limit(&input, 100);
        let peak = out.as_flattened().iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!((0.9..=CEILING + 1e-6).contains(&peak), "{peak}");
        assert_eq!(limit(&input, 1), out);
    }

    #[test]
    fn the_gain_is_shared_by_both_sides_and_has_no_steps() {
        let mut input = vec![[0.5, -0.25]; 80000];
        input[1000] = [0.1, -1.9];
        let out = limit(&input, 441);
        let gain: Vec<f32> = (AHEAD..80000)
            .filter(|at| at - AHEAD != 1000)
            .map(|at| {
                assert!((out[at][0] + out[at][1] * 2.0).abs() < 1e-6);
                out[at][0] / 0.5
            })
            .collect();
        for pair in gain.windows(2) {
            assert!((pair[1] - pair[0]).abs() < 0.006, "{pair:?}");
        }
        // Down to a half when it arrives, and down only from then on.
        assert!((out[1000 + AHEAD][1] + 0.95).abs() < 1e-4);
        assert_eq!(gain[1000 - AHEAD - 2], 1.0);
        assert!((gain[1000 - AHEAD / 2] - 0.75).abs() < 0.01);
        // Slowly back.
        for at in [2000, 5000, 20000] {
            // The average lags by half its length behind the peak's end.
            let since = (at - 1000 - AHEAD / 2) as f32;
            let expected = 1.0 - 0.5 * (-since / 8820.0).exp();
            assert!((gain[at] - expected).abs() < 0.002, "{at}: {}", gain[at]);
        }
        for pair in gain[1100..].windows(2) {
            assert!((0.0..1e-4).contains(&(pair[1] - pair[0])), "{pair:?}");
        }
        // The last bit up to unity is not a step either.
        assert!(
            gain[25000..]
                .windows(2)
                .all(|pair| pair[1] - pair[0] < 8e-6)
        );
        assert_eq!(gain[79000], 1.0);
    }

    #[test]
    fn a_loud_tone_keeps_its_shape_and_the_gain_returns_to_one() {
        let mut input = tone(100.0, 2.0, 44100);
        input.extend(tone(100.0, 0.5, 44100 * 3));
        let out = limit(&input, 441);
        // Compare with the same tone scaled once, after the first cycles.
        for at in 22050..44100 - AHEAD {
            let expected = input[at - AHEAD][0] * 0.475;
            assert!((out[at][0] - expected).abs() < 0.03, "{at}");
        }
        assert_eq!(
            out[44100 * 4 - 10000..],
            input[44100 * 4 - 10000 - AHEAD..44100 * 4 - AHEAD]
        );
    }
}
