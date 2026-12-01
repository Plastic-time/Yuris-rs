// Separable inverse DCT with Q20 cosine weights. Symmetric output pairs
// share the even terms. No pass rounds before the final Q40 descale.
pub(super) fn inverse_dct(block: &[i16; 64]) -> [i16; 64] {
    if block[1..].iter().all(|&c| c == 0) {
        return [((i32::from(block[0]) + 4) >> 3).clamp(-256, 255) as i16; 64];
    }
    if block
        .iter()
        .enumerate()
        .all(|(i, &c)| c == 0 || i & 27 == 0)
    {
        // DC and frequency 4 have products exactly +/- 1/8. Computing
        // those rational values directly avoids a Q20 error below -n.5
        // accumulating by one pixel in each successive reference picture.
        return std::array::from_fn(|i| {
            let sx = if (i % 8 + 1) & 2 == 0 { 1 } else { -1 };
            let sy = if (i / 8 + 1) & 2 == 0 { 1 } else { -1 };
            let sum = i32::from(block[0])
                + sx * i32::from(block[4])
                + sy * i32::from(block[32])
                + sx * sy * i32::from(block[36]);
            ((sum + 4) >> 3).clamp(-256, 255) as i16
        });
    }
    let mut temporary = [[0_i64; 8]; 8];
    for (row, source) in temporary.iter_mut().zip(block.as_chunks::<8>().0) {
        *row = inverse_1d(source.map(i64::from));
    }
    let mut output = [0; 64];
    for x in 0..8 {
        let column = std::array::from_fn(|y| temporary[y][x]);
        for (y, sum) in inverse_1d(column).into_iter().enumerate() {
            output[y * 8 + x] = ((sum + (1_i64 << 39)) >> 40).clamp(-256, 255) as i16;
        }
    }
    output
}

fn inverse_1d([dc, one, two, three, four, five, six, seven]: [i64; 8]) -> [i64; 8] {
    if [one, two, three, four, five, six, seven]
        .iter()
        .all(|&v| v == 0)
    {
        return [dc * 370_728; 8];
    }
    // round(2^20 * cos((2*x+1)*k*pi/16) / 2), with the DC weight
    // divided by sqrt(2). Factoring preserves the exact integer matrix.
    let sum = (dc + four) * 370_728;
    let difference = (dc - four) * 370_728;
    let even_two = two * 484_379 + six * 200_636;
    let even_six = two * 200_636 - six * 484_379;
    let even = [
        sum + even_two,
        difference + even_six,
        difference - even_six,
        sum - even_two,
    ];
    let odd = [
        one * 514_214 + three * 435_930 + five * 291_279 + seven * 102_284,
        one * 435_930 - three * 102_284 - five * 514_214 - seven * 291_279,
        one * 291_279 - three * 514_214 + five * 102_284 + seven * 435_930,
        one * 102_284 - three * 291_279 + five * 435_930 - seven * 514_214,
    ];
    let mut output = [0; 8];
    for i in 0..4 {
        output[i] = even[i] + odd[i];
        output[7 - i] = even[i] - odd[i];
    }
    output
}
