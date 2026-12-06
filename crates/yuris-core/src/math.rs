//! Math command boundary. A host may retain an x87 result through conversion.

use crate::x87::Precision;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Pow,
    Sin,
    Cos,
    Sqrt,
    Atan2,
}

/// SQRT can load an integer without first rounding it to binary64.
#[derive(Clone, Copy, Debug)]
pub enum Operand {
    Integer(i64),
    Float(f64),
}

impl Operand {
    pub fn float(self) -> f64 {
        match self {
            Self::Integer(value) => value as f64,
            Self::Float(value) => value,
        }
    }
}

/// Both conversions come from the same result. `integer` is absent when the
/// backend only has a binary64 result and needs the VM's conversion rules.
#[derive(Clone, Copy, Debug)]
pub struct Result {
    pub float: f64,
    pub integer: Option<i64>,
}

pub trait Backend {
    fn evaluate(&self, op: Operation, precision: Precision, lhs: Operand, rhs: f64) -> Result;
}

/// Portable fallback with the existing binary64 and PC24 approximations.
pub struct Software;

impl Backend for Software {
    fn evaluate(&self, op: Operation, precision: Precision, lhs: Operand, rhs: f64) -> Result {
        let lhs = lhs.float();
        let float = match op {
            Operation::Pow => precision.pow(lhs, rhs),
            Operation::Sin => lhs.sin(),
            Operation::Cos => lhs.cos(),
            Operation::Sqrt => precision.sqrt(lhs),
            Operation::Atan2 => {
                let positive_axis = lhs == 0.0 && rhs >= 0.0 && !rhs.is_sign_negative();
                if positive_axis || rhs == f64::INFINITY && lhs.is_finite() {
                    0.0
                } else {
                    lhs.atan2(rhs)
                }
            }
        };
        Result {
            float,
            integer: None,
        }
    }
}
