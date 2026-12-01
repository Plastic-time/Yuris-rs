use std::sync::OnceLock;

// Separable inverse DCT with Q20 cosine weights. Both passes keep full
// precision; one final rounding avoids an intermediate rounding bias.
pub(super) fn inverse_dct(block: &[i16; 64]) -> [i16; 64] {
    if block[1..].iter().all(|&c| c == 0) {
        return [((i32::from(block[0]) + 4) >> 3).clamp(-256, 255) as i16; 64];
    }
    static MATRIX: OnceLock<[[i64; 8]; 8]> = OnceLock::new();
    let matrix = MATRIX.get_or_init(|| {
        std::array::from_fn(|x| {
            std::array::from_fn(|k| {
                let scale = if k == 0 { 0.5_f64.sqrt() } else { 1.0 };
                (scale
                    * ((2 * x + 1) as f64 * k as f64 * std::f64::consts::PI / 16.0).cos()
                    * 524_288.0)
                    .round() as i64
            })
        })
    });
    let mut temporary = [[0_i64; 8]; 8];
    for (row, source) in temporary.iter_mut().zip(block.as_chunks::<8>().0) {
        for (out, weights) in row.iter_mut().zip(matrix) {
            *out = source
                .iter()
                .zip(weights)
                .map(|(&a, &b)| i64::from(a) * b)
                .sum();
        }
    }
    let mut output = [0; 64];
    for (row, weights) in output.as_chunks_mut::<8>().0.iter_mut().zip(matrix) {
        for (x, out) in row.iter_mut().enumerate() {
            let sum: i64 = temporary.iter().zip(weights).map(|(r, &w)| r[x] * w).sum();
            *out = ((sum + (1_i64 << 39)) >> 40).clamp(-256, 255) as i16;
        }
    }
    output
}
