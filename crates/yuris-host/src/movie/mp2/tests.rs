use super::*;

#[test]
fn four_allocation_tables_have_their_normative_bit_totals() {
    for (rate, bitrate_index, bands, bits) in [
        (1, 8, 27, 88),
        (0, 10, 30, 94),
        (0, 4, 8, 26),
        (2, 4, 12, 38),
    ] {
        let header = Header::parse(0xfffd_0000 | (rate << 10) | (bitrate_index << 12)).unwrap();
        assert_eq!(header.limit, bands);
        assert_eq!(
            (0..header.limit)
                .map(|band| header.allocation(band).len().ilog2())
                .sum::<u32>(),
            bits
        );
        for band in 0..header.limit {
            let row = header.allocation(band);
            assert!(row.len().is_power_of_two());
            assert_eq!(row[0], 0);
            assert!(row.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }
}

#[test]
fn synthesis_window_has_unit_reconstruction_gain() {
    // An impulse is analyzed and synthesized without quantization. The
    // analysis formula is independent of the decoder's synthesis matrix.
    let mut history = [0.0; 1024];
    let mut input = [0.0; 512];
    let mut output = Vec::new();
    for block in 0..40 {
        input.copy_within(..480, 32);
        input[..32].fill(0.0);
        if block == 0 {
            input[0] = 1.0;
        }
        let mut intermediate = [0.0; 64];
        for (k, value) in intermediate.iter_mut().enumerate() {
            for i in 0..8 {
                let index = k + 64 * i;
                *value += input[index] * f64::from(ANALYSIS_WINDOW_Q21[index]) / 2_097_152.0;
            }
        }
        let subband = std::array::from_fn(|band| {
            intermediate
                .iter()
                .enumerate()
                .map(|(k, &value)| {
                    value
                        * ((2 * band + 1) as f64 * (k as f64 - 16.0) * std::f64::consts::PI / 64.0)
                            .cos()
                })
                .sum()
        });
        output.extend(synthesize(&mut history, &subband));
    }
    let (peak_index, &peak) = output
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .unwrap();
    assert!(
        (peak.abs() - 1.0).abs() < 0.001,
        "peak {peak} at {peak_index}"
    );
    let residual: f64 = output
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != peak_index)
        .map(|(_, v)| v * v)
        .sum();
    assert!(residual < 1e-7, "residual {residual}");
}
