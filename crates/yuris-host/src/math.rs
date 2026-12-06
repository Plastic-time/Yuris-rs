//! The native MATH instruction sequences, isolated from the calling thread.

use yuris_core::math::{Backend, Operand, Operation, Result, Software};
use yuris_core::x87::Precision;

pub struct NativeMath;

impl Backend for NativeMath {
    fn evaluate(&self, op: Operation, precision: Precision, lhs: Operand, rhs: f64) -> Result {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            #[cfg(target_arch = "x86")]
            if !std::is_x86_feature_detected!("fxsr") {
                return Software.evaluate(op, precision, lhs, rhs);
            }
            // Classify bits before saving the environment. SSE comparisons
            // would consume subnormals according to the caller's DAZ mode.
            let (zero, negative, finite) = match lhs {
                Operand::Integer(value) => (value == 0, value < 0, true),
                Operand::Float(value) => {
                    let bits = value.to_bits();
                    (
                        bits & 0x7fff_ffff_ffff_ffff == 0,
                        bits >> 63 != 0,
                        bits & 0x7ff0_0000_0000_0000 != 0x7ff0_0000_0000_0000,
                    )
                }
            };
            let rhs_bits = rhs.to_bits();
            let rhs_finite = rhs_bits & 0x7ff0_0000_0000_0000 != 0x7ff0_0000_0000_0000;
            // These CRT exception paths have not been reduced to an x87 kernel.
            if op == Operation::Pow && (zero || negative || !finite || !rhs_finite)
                || op == Operation::Atan2 && (!finite || !rhs_finite)
            {
                return Software.evaluate(op, precision, lhs, rhs);
            }
            if op == Operation::Atan2 && zero && rhs_bits >> 63 == 0 {
                return Result {
                    float: 0.0,
                    integer: Some(0),
                };
            }
            hardware(op, precision, lhs, rhs)
        }
        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
        Software.evaluate(op, precision, lhs, rhs)
    }
}

#[cfg(all(test, any(target_arch = "x86", target_arch = "x86_64")))]
#[path = "math/tests.rs"]
mod tests;

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[repr(C, align(16))]
struct Frame {
    saved: [u8; 512],
    a: f64,
    b: f64,
    input: i64,
    convert_input: u16,
    float: f64,
    integer: i64,
    scaled: f64,
    scale: f64,
    two_pi: [u8; 10],
    active: u16,
    caller: u16,
    truncate: u16,
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[allow(unsafe_code)]
fn hardware(op: Operation, precision: Precision, lhs: Operand, rhs: f64) -> Result {
    use core::arch::asm;
    use core::mem::offset_of;

    let caller = if precision == Precision::Bits24 {
        0x007f
    } else {
        0x027f
    };
    let active = match op {
        Operation::Atan2 => 0x133f,
        Operation::Sin | Operation::Cos => 0x027f,
        _ => caller,
    };
    let mut frame = Frame {
        saved: [0; 512],
        a: if let Operand::Float(value) = lhs {
            value
        } else {
            0.0
        },
        b: rhs,
        input: if let Operand::Integer(value) = lhs {
            value
        } else {
            0
        },
        convert_input: u16::from(matches!(lhs, Operand::Integer(_)) && op != Operation::Sqrt),
        float: 0.0,
        integer: 0,
        scaled: 0.0,
        scale: 1536.0,
        // The native scaled 2*pi range-reduction constant, not an f64 pi.
        two_pi: [0x35, 0xc2, 0x68, 0x21, 0xa2, 0xda, 0x0f, 0xc9, 0x3e, 0x40],
        active,
        caller,
        truncate: caller | 0x0c00,
    };
    macro_rules! operation {
        ($save:literal, $restore:literal, $($kernel:literal),+ $(,)?) => {
            // SAFETY: Frame is initialized, uniquely borrowed and 16-byte aligned.
            // Every memory operand stays inside it. FNINIT masks exceptions.
            // The kernel leaves one value; FISTP empties the stack before the
            // saved environment is restored. All x87 registers are clobbers,
            // so the asm contract supplies an empty stack on entry and exit.
            // No Rust code runs with the temporary control word or environment.
            unsafe { asm!(
                $save,
                "fninit",
                "/* frame offsets: {a}, {b}, {input}, {two_pi}, {scale}, {scaled} */",
                "fldcw word ptr [{p} + {active}]",
                "cmp word ptr [{p} + {convert_input}], 0", "je 5f",
                "fild qword ptr [{p} + {input}]", "fstp qword ptr [{p} + {a}]", "5:",
                $($kernel,)+
                "fldcw word ptr [{p} + {caller}]",
                "fst qword ptr [{p} + {float}]",
                "fldcw word ptr [{p} + {truncate}]",
                "fistp qword ptr [{p} + {integer}]",
                $restore,
                p = in(reg) &mut frame,
                active = const offset_of!(Frame, active),
                caller = const offset_of!(Frame, caller),
                truncate = const offset_of!(Frame, truncate),
                float = const offset_of!(Frame, float),
                integer = const offset_of!(Frame, integer),
                // Fixed operands let all kernels share the same frame layout.
                a = const offset_of!(Frame, a),
                b = const offset_of!(Frame, b),
                input = const offset_of!(Frame, input),
                convert_input = const offset_of!(Frame, convert_input),
                two_pi = const offset_of!(Frame, two_pi),
                scale = const offset_of!(Frame, scale),
                scaled = const offset_of!(Frame, scaled),
                out("eax") _,
                out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _,
                out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _,
                options(nostack),
            ) }
        };
    }
    macro_rules! run {
        ($($kernel:literal),+ $(,)?) => {{
            #[cfg(target_arch = "x86_64")]
            operation!("fxsave64 [{p}]", "fxrstor64 [{p}]", $($kernel),+);
            #[cfg(target_arch = "x86")]
            operation!("fxsave [{p}]", "fxrstor [{p}]", $($kernel),+);
        }};
    }
    macro_rules! trig {
        ($instruction:literal) => {
            run!(
                "fld qword ptr [{p} + {a}]",
                $instruction,
                "fnstsw ax",
                "test ax, 0x0400",
                "jz 3f",
                "fld tbyte ptr [{p} + {two_pi}]",
                "fxch st(1)",
                "2:",
                "fprem1",
                "fnstsw ax",
                "test ax, 0x0400",
                "jnz 2b",
                "fstp st(1)",
                $instruction,
                "3:",
                // The PC24 CRT return spills an inexact result to binary64.
                "fnstsw ax",
                "test ax, 0x0020",
                "jz 4f",
                "cmp word ptr [{p} + {caller}], 0x007f",
                "jne 4f",
                "fstp qword ptr [{p} + {float}]",
                "fld qword ptr [{p} + {float}]",
                "4:",
            )
        };
    }
    match op {
        Operation::Sin => trig!("fsin"),
        Operation::Cos => trig!("fcos"),
        Operation::Sqrt => match lhs {
            Operand::Integer(_) => run!("fild qword ptr [{p} + {input}]", "fsqrt"),
            Operand::Float(_) => run!("fld qword ptr [{p} + {a}]", "fsqrt"),
        },
        Operation::Atan2 => run!(
            "fld qword ptr [{p} + {a}]",
            "fld qword ptr [{p} + {b}]",
            "fabs",
            "fxch st(1)",
            "fabs",
            "fxch st(1)",
            "fpatan",
            "test byte ptr [{p} + {b} + 7], 0x80",
            "jz 2f",
            "fldpi",
            "fsubrp st(1), st(0)",
            "2:",
            "test byte ptr [{p} + {a} + 7], 0x80",
            "jz 3f",
            "fchs",
            "3:",
            // The CRT's underflow handler first stores the result scaled by
            // 2^1536. Keep the original ST0 for the direct integer conversion.
            "fst qword ptr [{p} + {float}]",
            "test word ptr [{p} + {float} + 6], 0x7ff0",
            "jnz 4f",
            "fld st(0)",
            "fld qword ptr [{p} + {scale}]",
            "fxch st(1)",
            "fscale",
            "fstp st(1)",
            "fstp qword ptr [{p} + {scaled}]",
            "4:",
        ),
        Operation::Pow => run!(
            "fld qword ptr [{p} + {b}]",
            "fld qword ptr [{p} + {a}]",
            "fyl2x",
            "fld st(0)",
            "frndint",
            "fsubr st(1), st(0)",
            "fxch st(1)",
            "fchs",
            "f2xm1",
            "fld1",
            "faddp st(1), st(0)",
            "fscale",
            "fstp st(1)",
        ),
    }
    if op == Operation::Atan2 && frame.float.to_bits() & 0x7ff0_0000_0000_0000 == 0 {
        frame.float = atan_underflow(frame.scaled);
    }
    Result {
        float: frame.float,
        integer: Some(frame.integer),
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
fn atan_underflow(scaled: f64) -> f64 {
    // Native masked-underflow return: normalize the scaled binary64 store,
    // then shift its significand into subnormal storage without rounding.
    // Values below the smallest frexp exponent return positive zero. The
    // boundary exponent retains the sign even when shifting leaves zero.
    let bits = scaled.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i32 - 1022 - 1536;
    if exponent < -1074 {
        return 0.0;
    }
    let significand = (bits & 0x000f_ffff_ffff_ffff) | (1 << 52);
    let magnitude = significand >> (-1021 - exponent);
    f64::from_bits((bits & (1 << 63)) | magnitude)
}
