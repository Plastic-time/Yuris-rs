use std::f64::consts::{FRAC_PI_2, PI, TAU};

#[derive(Clone, Copy, Default)]
struct Complex {
    re: f64,
    im: f64,
}

impl Complex {
    fn polar(angle: f64) -> Self {
        let (im, re) = angle.sin_cos();
        Self { re, im }
    }

    fn multiply(self, other: Self) -> Self {
        Self {
            re: self.re * other.re - self.im * other.im,
            im: self.re * other.im + self.im * other.re,
        }
    }
}

pub(super) struct Mdct {
    n: usize,
    reverse: Vec<usize>,
    input_rotation: Vec<Complex>,
    output_rotation: Vec<Complex>,
    roots: Vec<Vec<Complex>>,
    windows: [Vec<f64>; 4],
}

impl Mdct {
    pub fn new(n: usize, short: usize) -> Self {
        let log = n.trailing_zeros();
        let reverse = (0..n)
            .map(|index| index.reverse_bits() >> (usize::BITS - log))
            .collect();
        let input_rotation = (0..n / 2)
            .map(|index| Complex::polar(PI * index as f64 / n as f64))
            .collect();
        let output_rotation = (0..n)
            .map(|index| Complex::polar(PI * (index as f64 + n as f64 / 4.0 + 0.5) / n as f64))
            .collect();
        let mut roots = Vec::new();
        let mut width = 2;
        while width <= n {
            roots.push(
                (0..width / 2)
                    .map(|index| Complex::polar(TAU * index as f64 / width as f64))
                    .collect(),
            );
            width *= 2;
        }
        let windows = std::array::from_fn(|flags| window(n, short, flags & 2 != 0, flags & 1 != 0));
        Self {
            n,
            reverse,
            input_rotation,
            output_rotation,
            roots,
            windows,
        }
    }

    pub fn inverse(&self, spectrum: &[f64], previous_long: bool, next_long: bool) -> Vec<f64> {
        let mut work = vec![Complex::default(); self.n];
        for (index, &value) in spectrum.iter().enumerate() {
            let rotation = self.input_rotation[index];
            work[self.reverse[index]] = Complex {
                re: value * rotation.re,
                im: value * rotation.im,
            };
        }
        let mut width = 2;
        for roots in &self.roots {
            for block in work.chunks_exact_mut(width) {
                let (left, right) = block.split_at_mut(width / 2);
                for ((low, high), &root) in left.iter_mut().zip(right).zip(roots) {
                    let even = *low;
                    let odd = high.multiply(root);
                    *low = Complex {
                        re: even.re + odd.re,
                        im: even.im + odd.im,
                    };
                    *high = Complex {
                        re: even.re - odd.re,
                        im: even.im - odd.im,
                    };
                }
            }
            width *= 2;
        }
        let flags = usize::from(previous_long) * 2 + usize::from(next_long);
        (0..self.n)
            .map(|index| {
                let transformed =
                    work[(index + self.n / 4) % self.n].multiply(self.output_rotation[index]);
                transformed.re * self.windows[flags][index]
            })
            .collect()
    }
}

fn window(n: usize, short: usize, previous_long: bool, next_long: bool) -> Vec<f64> {
    let (left_start, left_end) = if previous_long {
        (0, n / 2)
    } else {
        (n / 4 - short / 4, n / 4 + short / 4)
    };
    let (right_start, right_end) = if next_long {
        (n / 2, n)
    } else {
        (n * 3 / 4 - short / 4, n * 3 / 4 + short / 4)
    };
    let mut values = vec![0.0; n];
    for (index, value) in values
        .iter_mut()
        .enumerate()
        .take(left_end)
        .skip(left_start)
    {
        let inner = (((index - left_start) as f64 + 0.5) / (left_end - left_start) as f64
            * FRAC_PI_2)
            .sin();
        *value = (FRAC_PI_2 * inner * inner).sin();
    }
    values[left_end..right_start].fill(1.0);
    for (index, value) in values
        .iter_mut()
        .enumerate()
        .take(right_end)
        .skip(right_start)
    {
        let inner = (((index - right_start) as f64 + 0.5) / (right_end - right_start) as f64
            * FRAC_PI_2
            + FRAC_PI_2)
            .sin();
        *value = (FRAC_PI_2 * inner * inner).sin();
    }
    values
}

pub(super) fn overlap(previous: &[Vec<f64>], current: &[Vec<f64>]) -> Vec<f64> {
    let old_n = previous[0].len();
    let new_n = current[0].len();
    let frames = old_n / 4 + new_n / 4;
    let mut result = Vec::with_capacity(frames * current.len());
    for frame in 0..frames {
        for (old, new) in previous.iter().zip(current) {
            let first = old.get(old_n / 2 + frame).copied().unwrap_or(0.0);
            let second = (new_n / 2 + frame)
                .checked_sub(frames)
                .and_then(|index| new.get(index))
                .copied()
                .unwrap_or(0.0);
            result.push(first + second);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_synthesis_matches_the_imdct_definition_without_extra_normalization() {
        for n in [64, 128, 256] {
            let spectrum = (0..n / 2)
                .map(|index| ((index * 17 % 31) as f64 - 11.0) / 13.0)
                .collect::<Vec<_>>();
            let plan = Mdct::new(n, 64);
            for (previous, next) in [(true, true), (true, false), (false, true), (false, false)] {
                let decoded = plan.inverse(&spectrum, previous, next);
                let window = window(n, 64, previous, next);
                for sample in 0..n {
                    let expected: f64 = spectrum
                        .iter()
                        .enumerate()
                        .map(|(bin, &value)| {
                            value
                                * (TAU / n as f64
                                    * (sample as f64 + 0.5 + n as f64 / 4.0)
                                    * (bin as f64 + 0.5))
                                    .cos()
                        })
                        .sum();
                    assert!(
                        (decoded[sample] - expected * window[sample]).abs() < 1e-9,
                        "n={n}, sample={sample}"
                    );
                }
            }
        }
    }

    #[test]
    fn overlap_returns_previous_center_to_current_center_in_channel_order() {
        let previous = vec![
            (0..64).map(f64::from).collect(),
            (100..164).map(f64::from).collect(),
        ];
        let current = vec![
            (200..328).map(f64::from).collect(),
            (400..528).map(f64::from).collect(),
        ];
        let output = overlap(&previous, &current);
        assert_eq!(output.len(), 96);
        assert_eq!(&output[..4], &[248.0, 548.0, 250.0, 550.0]);
        assert_eq!(&output[94..], &[263.0, 463.0]);
        let previous = vec![(0..128).map(f64::from).collect()];
        let current = vec![(200..264).map(f64::from).collect()];
        let output = overlap(&previous, &current);
        assert_eq!(output.len(), 48);
        assert_eq!(output[0], 64.0);
        assert_eq!(output[15], 79.0);
        assert_eq!(output[16], 280.0);
        assert_eq!(output[47], 342.0);
    }

    #[test]
    fn hybrid_window_has_exact_zero_and_unity_spans_and_complementary_slopes() {
        let values = window(256, 64, false, false);
        assert!(values[..48].iter().all(|&value| value == 0.0));
        assert!(values[80..176].iter().all(|&value| value == 1.0));
        assert!(values[208..].iter().all(|&value| value == 0.0));
        let first = (FRAC_PI_2 * (PI / 128.0).sin().powi(2)).sin();
        assert!((values[48] - first).abs() < 1e-15);
        for offset in 0..32 {
            assert!(
                (values[48 + offset].powi(2) + values[176 + offset].powi(2) - 1.0).abs() < 1e-14
            );
        }
    }
}
