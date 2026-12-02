//! Windowed-sinc rate conversion for small clock corrections.

const TAPS: usize = 32;
const HALF: usize = TAPS / 2;
const PHASES: usize = 256;
const ONE: u64 = 1 << 32;

/// Stereo converter whose ratio may change between blocks. At exactly 1:1
/// the output is the input, delayed by `HALF` frames.
pub(super) struct Resampler {
    /// One row per phase, plus the row of the next whole frame.
    table: Vec<[f32; TAPS]>,
    /// `HALF - 1` frames of history, then everything not consumed yet.
    input: Vec<[f32; 2]>,
    /// Position past the last history frame, in 1/2^32 frames below one.
    fraction: u64,
    step: u64,
}

impl Resampler {
    pub(super) fn new() -> Self {
        let table = (0..=PHASES)
            .map(|phase| {
                let offset = phase as f64 / PHASES as f64;
                std::array::from_fn(|tap| {
                    let x = tap as f64 - (HALF - 1) as f64 - offset;
                    (sinc(x) * kaiser(x / HALF as f64)) as f32
                })
            })
            .collect();
        Self {
            table,
            input: vec![[0.0; 2]; HALF - 1],
            fraction: 0,
            step: ONE,
        }
    }

    pub(super) fn reset(&mut self) {
        self.input.clear();
        self.input.resize(HALF - 1, [0.0; 2]);
        self.fraction = 0;
        self.step = ONE;
    }

    /// Consume `1 + correction` input frames per output frame.
    pub(super) fn set_correction(&mut self, correction: f64) {
        self.step = ((1.0 + correction) * ONE as f64) as u64;
    }

    pub(super) fn push(&mut self, pcm: &[[f32; 2]], mut output: impl FnMut([f32; 2])) {
        self.input.extend_from_slice(pcm);
        let mut first = 0;
        while first + TAPS <= self.input.len() {
            let window = &self.input[first..first + TAPS];
            output(if self.fraction == 0 {
                window[HALF - 1]
            } else {
                self.sample(window)
            });
            let next = self.fraction + self.step;
            first += (next / ONE) as usize;
            self.fraction = next % ONE;
        }
        self.input.drain(..first.min(self.input.len()));
    }

    fn sample(&self, window: &[[f32; 2]]) -> [f32; 2] {
        let at = self.fraction as f64 / ONE as f64 * PHASES as f64;
        let row = at as usize;
        let blend = (at - row as f64) as f32;
        let mut sum = [0f32; 2];
        for (frame, (a, b)) in window
            .iter()
            .zip(self.table[row].iter().zip(&self.table[row + 1]))
        {
            let weight = a + (b - a) * blend;
            sum[0] += weight * frame[0];
            sum[1] += weight * frame[1];
        }
        sum
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        let x = x * std::f64::consts::PI;
        x.sin() / x
    }
}

/// Kaiser window, beta 9: the side lobes stay below the 16-bit noise.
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
        bessel(9.0 * (1.0 - x * x).sqrt()) / bessel(9.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert(correction: f64, input: &[[f32; 2]], block: usize) -> Vec<[f32; 2]> {
        let mut resampler = Resampler::new();
        resampler.set_correction(correction);
        let mut out = Vec::new();
        for block in input.chunks(block) {
            resampler.push(block, |frame| out.push(frame));
        }
        out
    }

    fn sine(frequency: f64, rate: f64, count: usize) -> Vec<[f32; 2]> {
        (0..count)
            .map(|i| {
                let x = (i as f64 * frequency * std::f64::consts::TAU / rate).sin();
                [(x * 1.6) as f32, (x * -0.8) as f32]
            })
            .collect()
    }

    #[test]
    fn one_to_one_is_exact_and_blocks_do_not_matter() {
        let input = sine(3001.0, 44100.0, 3000);
        for block in [1, 31, 32, 441, 3000] {
            assert_eq!(convert(0.0, &input, block), input[..3000 - HALF]);
        }
        for correction in [-0.005, 0.0001, 0.005] {
            let whole = convert(correction, &input, 3000);
            for block in [1, 31, 441] {
                assert_eq!(convert(correction, &input, block), whole);
            }
        }
    }

    #[test]
    fn a_corrected_tone_is_the_same_tone_at_the_other_rate() {
        for correction in [-0.005, -0.0001, 0.0001, 0.005] {
            for frequency in [50.0, 1000.0, 8000.0, 15000.0] {
                let out = convert(correction, &sine(frequency, 44100.0, 20000), 441);
                let expected = sine(frequency, 44100.0 / (1.0 + correction), out.len());
                assert!((out.len() as f64 - 19984.0 / (1.0 + correction)).abs() < 2.0);
                let error: f64 = out[100..]
                    .iter()
                    .zip(&expected[100..])
                    .map(|(a, b)| f64::from(a[0] - b[0]).powi(2))
                    .sum();
                let noise = (error / (out.len() - 100) as f64).sqrt() / 1.6;
                assert!(noise < 5e-5, "{frequency} at {correction}: {noise}");
                assert!(
                    out.iter()
                        .zip(&expected)
                        .skip(100)
                        .all(|(a, b)| (a[1] - b[1]).abs() < 1e-4)
                );
            }
        }
    }

    #[test]
    fn peaks_are_kept_and_reset_forgets_everything() {
        for correction in [0.0, 0.0031] {
            let out = convert(correction, &[[3.0, -3.0]; 2000], 441);
            for frame in &out[40..] {
                assert!((frame[0] - 3.0).abs() < 1e-3 && (frame[1] + 3.0).abs() < 1e-3);
            }
        }
        let mut resampler = Resampler::new();
        resampler.set_correction(0.004);
        resampler.push(&[[0.9; 2]; 100], |_| ());
        resampler.reset();
        let mut out = Vec::new();
        resampler.push(&[[0.7; 2]; 100], |f| out.push(f));
        assert_eq!(out, [[0.7; 2]; 84]);
        resampler.reset();
        resampler.set_correction(0.004);
        let mut again = Vec::new();
        resampler.push(&[[0.7; 2]; 100], |f| again.push(f));
        assert_eq!(again, convert(0.004, &[[0.7; 2]; 100], 100));
    }
}
