//! The interpolation of the system's DirectSound mixer.
//!
//! The impulse responses measured at 22050 and 44100 to 48000 Hz are one
//! Kaiser-windowed sinc. A buffer whose frequency was changed
//! goes through four-point Lagrange interpolation instead.

const PHASES: usize = 512;
const CUTOFF: f64 = 0.96634;
const WIDTH: f64 = 31.042;
const BETA: f64 = 9.998;

pub(crate) struct Kernel {
    half: usize,
    /// One row per phase, plus the row of the next whole frame.
    table: Vec<f32>,
}

impl Kernel {
    pub(crate) fn bounded(source: u32, output: u32, bytes: usize) -> Option<Self> {
        if source == 0 || output == 0 {
            return None;
        }
        let stretch = (f64::from(source) / f64::from(output)).max(1.0);
        let half = ((WIDTH * stretch) as usize)
            .checked_add(1)?
            .checked_next_multiple_of(2)?;
        let storage = half
            .checked_mul(2)?
            .checked_mul(PHASES + 1)?
            .checked_mul(size_of::<f32>())?;
        (storage <= bytes).then(|| Self::new(source, output))
    }
    /// Frames of a faster source are averaged over as many more of them.
    pub(super) fn new(source: u32, output: u32) -> Self {
        let stretch = (f64::from(source) / f64::from(output)).max(1.0);
        let half = ((WIDTH * stretch) as usize + 1).next_multiple_of(2);
        let taps = half * 2;
        let table = (0..(PHASES + 1) * taps)
            .map(|at| {
                let offset = (at / taps) as f64 / PHASES as f64;
                let x = ((at % taps) as f64 - (half - 1) as f64 - offset) / stretch;
                (CUTOFF / stretch * sinc(CUTOFF * x) * kaiser(x / WIDTH)) as f32
            })
            .collect();
        Self { half, table }
    }

    pub(crate) fn half(&self) -> usize {
        self.half
    }

    /// The value `fraction` of a frame after the middle of the window.
    pub(crate) fn sample(&self, window: &[[f32; 2]], fraction: f64) -> [f32; 2] {
        let at = fraction * PHASES as f64;
        let row = (at as usize).min(PHASES - 1);
        let blend = (at - row as f64) as f32;
        let taps = self.half * 2;
        let (a, b) = self.table[row * taps..(row + 2) * taps].split_at(taps);
        // Four sums side by side, which the compiler can do at once.
        let mut sums = [[0f32; 2]; 4];
        let weights = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0);
        for (frames, (a, b)) in window.as_chunks::<4>().0.iter().zip(weights) {
            for lane in 0..4 {
                let weight = a[lane] + (b[lane] - a[lane]) * blend;
                sums[lane][0] += weight * frames[lane][0];
                sums[lane][1] += weight * frames[lane][1];
            }
        }
        [0, 1].map(|ch| sums[0][ch] + sums[1][ch] + (sums[2][ch] + sums[3][ch]))
    }
}

/// The value at `t` between the second and the third of four frames.
pub(super) fn cubic(frames: &[[f32; 2]], t: f32) -> [f32; 2] {
    let weights = [
        -t * (t - 1.0) * (t - 2.0) / 6.0,
        (t * t - 1.0) * (t - 2.0) / 2.0,
        -t * (t + 1.0) * (t - 2.0) / 2.0,
        t * (t * t - 1.0) / 6.0,
    ];
    [0, 1].map(|ch| {
        frames
            .iter()
            .zip(weights)
            .map(|(frame, weight)| frame[ch] * weight)
            .sum()
    })
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        let x = x * std::f64::consts::PI;
        x.sin() / x
    }
}

fn kaiser(x: f64) -> f64 {
    fn bessel(x: f64) -> f64 {
        let mut term = 1.0;
        let mut sum = 1.0;
        for k in 1..40 {
            term *= (x / 2.0 / f64::from(k)).powi(2);
            sum += term;
        }
        sum
    }
    if x.abs() >= 1.0 {
        0.0
    } else {
        bessel(BETA * (1.0 - x * x).sqrt()) / bessel(BETA)
    }
}
