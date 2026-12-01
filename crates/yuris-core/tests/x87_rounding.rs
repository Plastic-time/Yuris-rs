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
