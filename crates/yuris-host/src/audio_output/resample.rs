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
    input: Vec<[i16; 2]>,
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
            input: vec![[0; 2]; HALF - 1],
            fraction: 0,
            step: ONE,
        }
    }

    pub(super) fn reset(&mut self) {
        self.input.clear();
        self.input.resize(HALF - 1, [0; 2]);
        self.fraction = 0;
        self.step = ONE;
    }

    /// Consume `1 + correction` input frames per output frame.
    pub(super) fn set_correction(&mut self, correction: f64) {
        self.step = ((1.0 + correction) * ONE as f64) as u64;
    }

    pub(super) fn push(&mut self, pcm: &[u8], mut output: impl FnMut([u8; 4])) {
        let (frames, _) = pcm.as_chunks::<4>();
        self.input.extend(
            frames
                .iter()
                .map(|f| [0, 2].map(|at| i16::from_le_bytes([f[at], f[at + 1]]))),
        );
        let mut first = 0;
        while first + TAPS <= self.input.len() {
            let window = &self.input[first..first + TAPS];
            let frame = if self.fraction == 0 {
                window[HALF - 1]
            } else {
                self.sample(window)
            };
            let [l, r] = frame.map(i16::to_le_bytes);
            output([l[0], l[1], r[0], r[1]]);
            let next = self.fraction + self.step;
            first += (next / ONE) as usize;
            self.fraction = next % ONE;
        }
        self.input.drain(..first.min(self.input.len()));
    }

    fn sample(&self, window: &[[i16; 2]]) -> [i16; 2] {
        let at = self.fraction as f64 / ONE as f64 * PHASES as f64;
        let row = at as usize;
        let blend = (at - row as f64) as f32;
        let mut sum = [0f32; 2];
        for (frame, (a, b)) in window
            .iter()
            .zip(self.table[row].iter().zip(&self.table[row + 1]))
        {
            let weight = a + (b - a) * blend;
            sum[0] += weight * f32::from(frame[0]);
            sum[1] += weight * f32::from(frame[1]);
        }
        // `as` saturates, which is the clipping a full-scale peak needs.
        sum.map(|value| value.round() as i16)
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

    fn convert(correction: f64, input: &[[i16; 2]], block: usize) -> Vec<[i16; 2]> {
        let mut resampler = Resampler::new();
        resampler.set_correction(correction);
        let bytes: Vec<u8> = input
            .iter()
            .flat_map(|f| f.map(i16::to_le_bytes).into_iter().flatten())
            .collect();
        let mut out = Vec::new();
        for block in bytes.chunks(block * 4) {
            resampler.push(block, |f| {
                out.push([
                    i16::from_le_bytes([f[0], f[1]]),
                    i16::from_le_bytes([f[2], f[3]]),
                ]);
            });
        }
        out
    }

    fn sine(frequency: f64, rate: f64, count: usize) -> Vec<[i16; 2]> {
        (0..count)
            .map(|i| {
                let x = (i as f64 * frequency * std::f64::consts::TAU / rate).sin();
                [(x * 20000.0).round() as i16, (x * -10000.0).round() as i16]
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
                let noise = (error / (out.len() - 100) as f64).sqrt() / 14142.0;
                assert!(noise < 1e-4, "{frequency} at {correction}: {noise}");
                assert!(
                    out.iter()
                        .zip(&expected)
                        .skip(100)
                        .all(|(a, b)| (a[1] - b[1]).abs() < 4)
                );
            }
        }
    }

    #[test]
    fn peaks_clip_instead_of_wrapping_and_reset_forgets_everything() {
        let square: Vec<_> = (0..2000)
            .map(|i| {
                if i / 20 % 2 == 0 {
                    [32767; 2]
                } else {
                    [-32768; 2]
                }
            })
            .collect();
        let out = convert(0.0031, &square, 441);
        for (at, frame) in out.iter().enumerate().skip(40) {
            let phase = at as f64 * 1.0031 / 20.0;
            if (0.2..0.8).contains(&phase.fract()) {
                assert_eq!(frame[0] > 0, (phase as usize).is_multiple_of(2), "{at}");
            }
        }
        let mut resampler = Resampler::new();
        resampler.set_correction(0.004);
        resampler.push(&[99; 400], |_| ());
        resampler.reset();
        let mut out = Vec::new();
        resampler.push(&[7; 400], |f| out.push(f));
        assert_eq!(out, vec![[7; 4]; 84]);
        resampler.reset();
        resampler.set_correction(0.004);
        let mut again = Vec::new();
        resampler.push(&[7; 400], |f| again.extend([0, 2].map(|at| f[at])));
        let fresh = convert(0.004, &[[0x0707; 2]; 100], 100);
        let fresh: Vec<u8> = fresh.iter().flat_map(|f| f.map(|s| s as u8)).collect();
        assert_eq!(again, fresh);
    }
}
