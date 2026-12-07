//! x87 precision control, independent of binary32's restricted exponent range.

/// Precision of arithmetic in the original thread, not the host's CPU thread.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Precision {
    Bits53,
    Bits24,
}

impl Precision {
    /// The selected 500 renderer changes its main thread's control word.
    /// Native sound and image workers retain `Bits53` in every supported build.
    pub const fn main_thread(version: u32) -> Self {
        if version == 500 {
            Self::Bits24
        } else {
            Self::Bits53
        }
    }

    #[inline]
    pub fn add(self, a: f64, b: f64) -> f64 {
        let sum = a + b;
        if self == Self::Bits53 || !sum.is_finite() {
            return sum;
        }
        let (large, small) = if a.abs() >= b.abs() { (a, b) } else { (b, a) };
        // FastTwoSum retains the bit that a binary64 intermediate can discard
        // at a PC24 midpoint, even when the operands' exponents are far apart.
        rounded(sum, small - (sum - large))
    }

    #[inline]
    pub fn sub(self, a: f64, b: f64) -> f64 {
        if self == Self::Bits53 {
            a - b
        } else {
            self.add(a, -b)
        }
    }

    #[inline]
    pub fn mul(self, a: f64, b: f64) -> f64 {
        if self == Self::Bits53 {
            return a * b;
        }
        if a == 0.0 || b == 0.0 || !a.is_finite() || !b.is_finite() {
            return a * b;
        }
        let (a_mantissa, a_exponent) = parts(a);
        let (b_mantissa, b_exponent) = parts(b);
        let product = a_mantissa * b_mantissa;
        let error = a_mantissa.mul_add(b_mantissa, -product);
        signed_scale(rounded(product, error), a_exponent + b_exponent, a, b)
    }

    #[inline]
    pub fn div(self, a: f64, b: f64) -> f64 {
        if self == Self::Bits53 {
            return a / b;
        }
        if a == 0.0 || b == 0.0 || !a.is_finite() || !b.is_finite() {
            return a / b;
        }
        let (a_mantissa, a_exponent) = parts(a);
        let (b_mantissa, b_exponent) = parts(b);
        let quotient = a_mantissa / b_mantissa;
        let error = (-quotient).mul_add(b_mantissa, a_mantissa);
        signed_scale(rounded(quotient, error), a_exponent - b_exponent, a, b)
    }

    #[inline]
    pub fn sqrt(self, a: f64) -> f64 {
        if self == Self::Bits53 || a <= 0.0 || !a.is_finite() {
            return a.sqrt();
        }
        let (mut mantissa, mut exponent) = parts(a);
        if exponent & 1 != 0 {
            mantissa *= 2.0;
            exponent -= 1;
        }
        let root = mantissa.sqrt();
        let error = (-root).mul_add(root, mantissa);
        scale(rounded(root, error), exponent / 2)
    }

    /// FILD m64 followed by division by the native coordinate unit (100).
    pub fn coordinate(self, value: i64) -> f64 {
        let high = value as f64;
        // FILD retains all 64 integer bits. The lost low part is at most
        // 512; division by 100 cannot overflow or underflow binary64.
        let low = (i128::from(value) - high as i128) as f64;
        let quotient = high / 100.0;
        if self == Self::Bits53 && low == 0.0 {
            return quotient;
        }
        let error = (-quotient).mul_add(100.0, high) + low;
        if self == Self::Bits24 {
            return rounded(quotient, error);
        }
        if error == 0.0 {
            return quotient;
        }
        // The exact quotient is at most one binary64 neighbor away. Compare
        // its residual in integer units with half that neighbor's spacing.
        let bits = quotient.to_bits();
        let next = f64::from_bits(if error.is_sign_negative() == quotient.is_sign_negative() {
            bits + 1
        } else {
            bits - 1
        });
        let half = (next - quotient).abs() * 50.0;
        if error.abs() > half || error.abs() == half && bits & 1 != 0 {
            next
        } else {
            quotient
        }
    }

    /// Positive powers use a PC24 store approximation outside the proved
    /// power-of-two integer domain. See the VM notes for its measured error.
    pub fn pow(self, base: f64, power: f64) -> f64 {
        if self == Self::Bits53 || base <= 0.0 {
            return base.powf(power);
        }
        let bits = base.to_bits();
        let exponent = ((bits >> 52) as i32 - 1023) as f64 * power;
        if bits & 0x000f_ffff_ffff_ffff == 0
            && base.is_normal()
            && power.is_finite()
            && power.fract() == 0.0
            && (-1022.0..=1022.0).contains(&exponent)
        {
            return scale(1.0, exponent as i32);
        }
        let value = base.powf(power);
        if value.is_finite() {
            rounded(value, 0.0)
        } else {
            value
        }
    }
}

/// FISTP under a truncating control word. NaN and values outside `i64`
/// store the integer indefinite, `i64::MIN`.
pub fn fistp(value: f64) -> i64 {
    if (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&value) {
        value as i64
    } else {
        i64::MIN
    }
}

// The residual is needed only at an exact PC24 midpoint. Its sign tells which
// side contains the exact result; a zero residual uses nearest-even.
fn rounded(value: f64, error: f64) -> f64 {
    let bits = value.to_bits();
    let magnitude = bits & 0x7fff_ffff_ffff_ffff;
    let drop = if magnitude >> 52 == 0 {
        (64 - magnitude.leading_zeros()).saturating_sub(24)
    } else {
        29
    };
    if drop == 0 {
        return value;
    }
    let mask = (1u64 << drop) - 1;
    let tail = magnitude & mask;
    let half = 1u64 << (drop - 1);
    let outward = if value.is_sign_negative() {
        -error
    } else {
        error
    };
    let up = tail > half
        || tail == half && (outward > 0.0 || outward == 0.0 && magnitude >> drop & 1 != 0);
    f64::from_bits((bits & !mask) + if up { 1 << drop } else { 0 })
}

// Normalize before product, quotient or root residuals: even a subnormal's
// residual must retain its sign. Both significands are then near one, so FMA
// cannot overflow or underflow. This is coefficient preparation, not a pixel loop.
fn parts(value: f64) -> (f64, i32) {
    let bits = value.to_bits() & 0x7fff_ffff_ffff_ffff;
    let exponent = (bits >> 52) as i32;
    let fraction = bits & 0x000f_ffff_ffff_ffff;
    if exponent == 0 {
        let shift = fraction.leading_zeros() - 11;
        (
            f64::from_bits(0x3ff0_0000_0000_0000 | (fraction << shift & 0x000f_ffff_ffff_ffff)),
            -1022 - shift as i32,
        )
    } else {
        (
            f64::from_bits(0x3ff0_0000_0000_0000 | fraction),
            exponent - 1023,
        )
    }
}

fn signed_scale(value: f64, exponent: i32, a: f64, b: f64) -> f64 {
    let value = scale(value, exponent);
    if a.is_sign_negative() != b.is_sign_negative() {
        -value
    } else {
        value
    }
}

// A PC24 intermediate is exactly representable in binary64 unless its exponent
// escapes that format. Keep that exponent separately until the final m64 store.
fn scale(value: f64, exponent: i32) -> f64 {
    let (mantissa, own_exponent) = parts(value);
    let exponent = exponent + own_exponent;
    if exponent > 1023 {
        return f64::INFINITY;
    }
    if exponent < -1075 {
        return 0.0;
    }
    if exponent >= -1022 {
        mantissa * f64::from_bits(((exponent + 1023) as u64) << 52)
    } else {
        // The first product is exact. Only the final product rounds to the
        // subnormal binary64 lattice, as FSTP m64 does after x87 arithmetic.
        mantissa * f64::MIN_POSITIVE * f64::from_bits(((exponent + 2045) as u64) << 52)
    }
}
