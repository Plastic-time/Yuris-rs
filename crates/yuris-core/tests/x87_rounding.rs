use yuris_core::x87::Precision;

// Native x87 CW007f/CW027f vectors. Each result includes the final FSTP m64.
#[test]
fn arithmetic_matches_native_midpoints_exponents_and_signed_zero() {
    let cases = [
        (
            "add",
            0x3ff0000000000000,
            0x3e70000000000000,
            0x3ff0000000000000,
            0x3ff0000010000000,
        ),
        (
            "add",
            0x3ff0000010000000,
            0x3c90000000000000,
            0x3ff0000020000000,
            0x3ff0000010000000,
        ),
        (
            "sub",
            0x3ff0000010000000,
            0xbc90000000000000,
            0x3ff0000020000000,
            0x3ff0000010000000,
        ),
        (
            "add",
            0x3ffffffff0000000,
            0,
            0x4000000000000000,
            0x3ffffffff0000000,
        ),
        (
            "mul",
            0x3ff199cf9ed2e007,
            0x3fed16eca564bfc2,
            0x3ff0000020000000,
            0x3ff0000010000000,
        ),
        (
            "div",
            0x3fefc9627a76048f,
            0x3fefc9625aaca234,
            0x3ff0000020000000,
            0x3ff0000010000000,
        ),
        (
            "sqrt",
            0x3ff0000020000011,
            0,
            0x3ff0000020000000,
            0x3ff0000010000000,
        ),
        ("add", 1, 0, 1, 1),
        ("mul", 1, 0x4000000000000000, 2, 2),
        ("div", 1, 0x4000000000000000, 0, 0),
        (
            "mul",
            0x47f0000000000000,
            0x4000000000000000,
            0x4800000000000000,
            0x4800000000000000,
        ),
        (
            "div",
            0x0170000000000000,
            0x4000000000000000,
            0x0160000000000000,
            0x0160000000000000,
        ),
        (
            "add",
            0x8000000000000000,
            0x8000000000000000,
            0x8000000000000000,
            0x8000000000000000,
        ),
        (
            "add",
            0x7fefffffffffffff,
            0x7fefffffffffffff,
            0x7ff0000000000000,
            0x7ff0000000000000,
        ),
        (
            "add",
            0x7ff0000000000000,
            0x3ff0000000000000,
            0x7ff0000000000000,
            0x7ff0000000000000,
        ),
    ];
    for (op, a, b, single, double) in cases {
        let a = f64::from_bits(a);
        let b = f64::from_bits(b);
        for (precision, expected) in [(Precision::Bits24, single), (Precision::Bits53, double)] {
            let actual = match op {
                "add" => precision.add(a, b),
                "sub" => precision.sub(a, b),
                "mul" => precision.mul(a, b),
                "div" => precision.div(a, b),
                "sqrt" => precision.sqrt(a),
                _ => unreachable!(),
            };
            assert_eq!(
                actual.to_bits(),
                expected,
                "{precision:?}: {a:e} {op} {b:e}"
            );
        }
    }
}

#[test]
fn only_the_selected_main_thread_uses_24_bit_arithmetic() {
    for version in [247, 290, 481, 555] {
        assert_eq!(Precision::main_thread(version), Precision::Bits53);
    }
    assert_eq!(Precision::main_thread(500), Precision::Bits24);
}

#[test]
fn coordinate_division_keeps_fild_bits_above_a_rounding_tie() {
    // Hardware FILD m64 / 100 / FSTP m64 under CW007f and CW027f.
    for (integer, single, double) in [
        (-33, 0xbfd5_1eb8_6000_0000, 0xbfd5_1eb8_51eb_851f),
        (1_677_721_700, 0x4170_0000_0000_0000, 0x4170_0000_1000_0000),
        (i64::MAX, 0x4374_7ae1_4000_0000, 0x4374_7ae1_47ae_147b),
        (
            1_801_439_958_322_380_801,
            0x4350_0000_2000_0000,
            0x4350_0000_1000_0000,
        ),
    ] {
        assert_eq!(Precision::Bits24.coordinate(integer).to_bits(), single);
        assert_eq!(Precision::Bits53.coordinate(integer).to_bits(), double);
    }
}

#[test]
fn coordinate_division_retains_large_integer_low_bits_at_53_bit_precision() {
    // Hardware FILD m64 / 100 / FSTP m64 under CW007f and CW027f.
    for (integer, single, double) in [
        (
            9_007_199_254_740_993,
            0x42d4_7ae1_4000_0000,
            0x42d4_7ae1_47ae_147c,
        ),
        (
            -9_007_199_254_740_993,
            0xc2d4_7ae1_4000_0000,
            0xc2d4_7ae1_47ae_147c,
        ),
        (
            4_611_686_018_427_388_405,
            0x4364_7ae1_4000_0000,
            0x4364_7ae1_47ae_147c,
        ),
        (
            -4_611_686_018_427_388_405,
            0xc364_7ae1_4000_0000,
            0xc364_7ae1_47ae_147c,
        ),
        (
            450_359_962_737_049_650,
            0x4330_0000_0000_0000,
            0x4330_0000_0000_0000,
        ),
        (
            450_359_962_737_049_750,
            0x4330_0000_0000_0000,
            0x4330_0000_0000_0002,
        ),
        (
            -450_359_962_737_049_650,
            0xc330_0000_0000_0000,
            0xc330_0000_0000_0000,
        ),
        (
            -450_359_962_737_049_750,
            0xc330_0000_0000_0000,
            0xc330_0000_0000_0002,
        ),
        (
            450_359_962_737_050_050,
            0x4330_0000_0000_0000,
            0x4330_0000_0000_0004,
        ),
        (
            450_359_962_737_050_150,
            0x4330_0000_0000_0000,
            0x4330_0000_0000_0006,
        ),
        (
            -450_359_962_737_050_050,
            0xc330_0000_0000_0000,
            0xc330_0000_0000_0004,
        ),
        (
            -450_359_962_737_050_150,
            0xc330_0000_0000_0000,
            0xc330_0000_0000_0006,
        ),
    ] {
        assert_eq!(Precision::Bits24.coordinate(integer).to_bits(), single);
        assert_eq!(Precision::Bits53.coordinate(integer).to_bits(), double);
    }
}

#[test]
fn pow_separates_the_proved_domain_and_the_documented_approximation() {
    for (base, power, expected) in [
        (2.0, 10.0, 1024.0),
        (0.5, -10.0, 1024.0),
        (4.0, -3.0, 0.015625),
    ] {
        assert_eq!(Precision::Bits24.pow(base, power), expected);
    }
    // Approved approximation: the hardware result for this case is
    // 3d4a62d8e0000000. Only a final PC24 rounding of host powf is modeled.
    let base = f64::from_bits(0x3ff5_f85e_e96f_6fd0);
    let power = f64::from_bits(0xc057_1aa6_a012_59a0);
    assert_eq!(
        Precision::Bits24.pow(base, power).to_bits(),
        0x3d4a_62d9_0000_0000
    );
    let negative = -f64::from_bits(0x3fff_58d6_1000_0000);
    assert_eq!(
        Precision::Bits24.pow(negative, 1.0).to_bits(),
        negative.to_bits()
    );
}
