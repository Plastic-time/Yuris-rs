use super::*;

#[test]
#[allow(unsafe_code)]
fn native_math_does_not_use_the_callers_daz_mode_for_zero_classification() {
    use core::arch::asm;
    let mut original = 0u32;
    // SAFETY: all MXCSR operands are initialized aligned u32 values. The
    // original control word is restored before any assertion can unwind.
    unsafe {
        asm!("stmxcsr [{}]", in(reg) &mut original, options(nostack));
    }
    let selected = 0x1f80u32 | 0x8040;
    unsafe {
        asm!("ldmxcsr [{}]", in(reg) &selected, options(nostack));
    }
    let mut results = Vec::new();
    for precision in [Precision::Bits24, Precision::Bits53] {
        for bits in [1, 2, 17, 0x000f_ffff_ffff_ffff, 0x8000_0000_0000_0001] {
            let result = NativeMath.evaluate(
                Operation::Atan2,
                precision,
                Operand::Float(f64::from_bits(bits)),
                1.,
            );
            results.push((bits, result.float.to_bits()));
        }
        let power = NativeMath.evaluate(
            Operation::Pow,
            precision,
            Operand::Float(f64::from_bits(1)),
            0.5,
        );
        results.push((0x1e60_0000_0000_0000, power.float.to_bits()));
    }
    unsafe {
        asm!("ldmxcsr [{}]", in(reg) &original, options(nostack));
    }
    assert!(
        results.iter().all(|(expected, actual)| expected == actual),
        "{results:x?}"
    );
}

#[test]
#[allow(unsafe_code)]
fn native_math_integer_inputs_preserve_the_callers_mxcsr_status() {
    use core::arch::asm;
    let mut original = 0u32;
    let selected = 0x1f92u32;
    let mut results = Vec::new();
    // SAFETY: initialized u32 control words; all exceptions remain masked,
    // and the original environment is restored before assertions.
    unsafe {
        asm!("stmxcsr [{}]", in(reg) &mut original, options(nostack));
    }
    for op in [
        Operation::Atan2,
        Operation::Sin,
        Operation::Cos,
        Operation::Sqrt,
        Operation::Pow,
    ] {
        unsafe {
            asm!("ldmxcsr [{}]", in(reg) &selected, options(nostack));
        }
        std::hint::black_box(NativeMath.evaluate(
            op,
            Precision::Bits53,
            Operand::Integer(9_007_199_254_740_993),
            1.,
        ));
        let mut after = 0u32;
        unsafe {
            asm!("stmxcsr [{}]", in(reg) &mut after, options(nostack));
        }
        results.push((op, after));
    }
    unsafe {
        asm!("ldmxcsr [{}]", in(reg) &original, options(nostack));
    }
    assert!(
        results.iter().all(|(_, actual)| *actual == selected),
        "{results:x?}"
    );
}

#[test]
fn native_math_atan_underflow_uses_the_crts_shifted_mantissa_return() {
    for (a, b, expected) in [
        (0x0000_0000_0000_0001, 0x3ff9_21fb_5444_2d18, 0),
        (0x8000_0000_0000_0001, 0x4009_21fb_5444_2d18, 0),
        (
            0x8000_0000_0000_0001,
            0x3ff9_21fb_5444_2d18,
            0x8000_0000_0000_0000,
        ),
        (
            0x954f_5fb6_19fd_0d16,
            0x5795_91c6_9a33_9a98,
            0x8000_0000_0000_2e8b,
        ),
    ] {
        for precision in [Precision::Bits24, Precision::Bits53] {
            let result = NativeMath.evaluate(
                Operation::Atan2,
                precision,
                Operand::Float(f64::from_bits(a)),
                f64::from_bits(b),
            );
            assert_eq!(result.float.to_bits(), expected, "{a:016x}/{b:016x}");
            assert_eq!(result.integer, Some(0));
        }
    }
}

#[test]
fn native_math_sin_reduces_large_angles_with_the_native_scaled_constant() {
    let value = Operand::Float(f64::from_bits(0x4415_af1d_78b5_8c40));
    let result = NativeMath.evaluate(Operation::Sin, Precision::Bits53, value, 0.);
    assert_eq!(result.float.to_bits(), 0xbfe7_5fda_9e4f_5dd5);
}

#[test]
fn native_math_preserves_quadrants_and_the_wide_integer_conversion() {
    for precision in [Precision::Bits24, Precision::Bits53] {
        for (y, x, expected) in [(1., 1., 0), (1., -1., 2), (-1., -1., -2), (-1., 1., 0)] {
            let result = NativeMath.evaluate(Operation::Atan2, precision, Operand::Float(y), x);
            assert_eq!(result.integer, Some(expected), "{y},{x}");
        }
        let result = NativeMath.evaluate(
            Operation::Atan2,
            precision,
            Operand::Float(f64::from_bits(0x3ff8_eb24_5cbe_e3a5)),
            1.,
        );
        assert_eq!(result.float.to_bits(), 1f64.to_bits());
        assert_eq!(result.integer, Some(0));
    }
}

#[test]
fn native_math_pow_uses_the_fractional_exponent_and_caller_precision() {
    for precision in [Precision::Bits24, Precision::Bits53] {
        for (base, exponent, expected) in [(4., 0.5, 2.), (2., -2., 0.25), (2., 10., 1024.)] {
            let result =
                NativeMath.evaluate(Operation::Pow, precision, Operand::Float(base), exponent);
            assert_eq!(result.float, expected);
        }
    }
}

#[test]
fn native_math_sqrt_loads_all_integer_bits_and_uses_fistp_indefinite() {
    // Rounding this FILD input to binary64 first changes the PC53 square root.
    let input = 18_014_398_777_917_437;
    let direct = NativeMath.evaluate(
        Operation::Sqrt,
        Precision::Bits53,
        Operand::Integer(input),
        0.,
    );
    let spilled = NativeMath.evaluate(
        Operation::Sqrt,
        Precision::Bits53,
        Operand::Float(input as f64),
        0.,
    );
    assert_ne!(direct.float.to_bits(), spilled.float.to_bits());
    assert_eq!(direct.float.to_bits(), 0x41a0_0000_0200_0000);
    assert_eq!(direct.integer, Some(134_217_729));
    let invalid = NativeMath.evaluate(Operation::Sqrt, Precision::Bits53, Operand::Float(-1.), 0.);
    assert!(invalid.float.is_nan());
    assert_eq!(invalid.integer, Some(i64::MIN));
}

#[test]
#[allow(unsafe_code)]
fn native_math_restores_the_callers_x87_environment() {
    use core::arch::asm;
    #[repr(C, align(16))]
    struct Context([u8; 512]);
    fn read() -> Context {
        let mut context = Context([0; 512]);
        // SAFETY: aligned writable 512-byte allocation; x87 stack unchanged.
        unsafe {
            #[cfg(target_arch = "x86_64")]
            asm!("fxsave64 [{}]", in(reg) &mut context, options(nostack));
            #[cfg(target_arch = "x86")]
            asm!("fxsave [{}]", in(reg) &mut context, options(nostack));
        }
        context
    }
    let original = read();
    let control = 0x0b7fu16;
    // SAFETY: seed a masked invalid status and an empty stack. Both loads
    // have matching pops, and the control word is an initialized u16.
    unsafe {
        asm!("fninit", "fldcw word ptr [{}]", "fldz", "fldz",
        "fdivp st(1), st(0)", "fstp st(0)", in(reg) &control,
        out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _,
        out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _, options(nostack));
    }
    let before = read();
    // The control, status and tag words, the opcode and the low 32 bits
    // of the instruction and data pointers. Windows can clear the rest of
    // the pointers when it switches threads, so it is left out.
    let kept = |context: &Context| [&context.0[..12], &context.0[16..20]].concat();
    let mut comparisons = Vec::new();
    for op in [
        Operation::Atan2,
        Operation::Sin,
        Operation::Cos,
        Operation::Pow,
        Operation::Sqrt,
    ] {
        for precision in [Precision::Bits24, Precision::Bits53] {
            let result = NativeMath.evaluate(op, precision, Operand::Float(1.5), 2.);
            std::hint::black_box(result);
            let after = read();
            comparisons.push((op, precision, kept(&before) == kept(&after)));
        }
    }
    // SAFETY: restore the initialized aligned context captured on this thread.
    unsafe {
        #[cfg(target_arch = "x86_64")]
        asm!("fxrstor64 [{}]", in(reg) &original, options(nostack));
        #[cfg(target_arch = "x86")]
        asm!("fxrstor [{}]", in(reg) &original, options(nostack));
    }
    assert!(
        comparisons.iter().all(|(_, _, equal)| *equal),
        "{comparisons:?}"
    );
}

/// Optional recorded native CRT corpus. No game files are part of the tests.
#[test]
fn native_math_recorded_corpus() {
    let Some(path) = std::env::var_os("YURIS_MATH_CORPUS") else {
        return;
    };
    let input = std::fs::read_to_string(path).unwrap();
    let mut different = Vec::new();
    let mut groups = std::collections::BTreeMap::<String, usize>::new();
    let mut total = 0;
    for line in input.lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<_> = line.split('\t').collect();
        assert_eq!(fields.len(), 7);
        let op = match fields[0] {
            "SIN" => Operation::Sin,
            "COS" => Operation::Cos,
            "SQRT" => Operation::Sqrt,
            "POW" => Operation::Pow,
            "ATAN2" => Operation::Atan2,
            value => panic!("unknown operation {value}"),
        };
        let precision = match fields[1] {
            "007f" => Precision::Bits24,
            "027f" => Precision::Bits53,
            value => panic!("unknown control word {value}"),
        };
        let bits = |s| u64::from_str_radix(s, 16).unwrap();
        let lhs = Operand::Float(f64::from_bits(bits(fields[2])));
        let rhs = f64::from_bits(bits(fields[3]));
        let actual = NativeMath.evaluate(op, precision, lhs, rhs);
        let float_equal = actual.float.to_bits() == bits(fields[4]);
        let integer_equal = fields[5] == "-" || actual.integer == Some(fields[5].parse().unwrap());
        total += 1;
        if !float_equal || !integer_equal {
            let group = fields[6].rsplit_once('/').unwrap().0.to_owned();
            *groups.entry(group).or_default() += 1;
            different.push((
                fields[6].to_owned(),
                format!("{:016x}", actual.float.to_bits()),
                actual.integer,
            ));
        }
    }
    eprintln!(
        "native MATH corpus: {total} cases, {} differences; first {:?}",
        different.len(),
        &different[..different.len().min(20)]
    );
    eprintln!("difference groups: {groups:?}");
    assert!(different.is_empty());
}
