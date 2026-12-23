use std::cmp::Ordering;
use std::rc::Rc;

use super::Fault;
use crate::x87::{Precision, fistp};
use crate::ybn::{Expression, Token, VariableForm};

pub(super) const MAX_TEXT: usize = 1024 * 1024;

/// Evaluator and conversion rules, independent of the thread's x87 precision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum NumericRules {
    Legacy,
    NativeFloat,
    Version500,
    Version555,
}

impl NumericRules {
    pub(super) const fn for_version(version: u32) -> Self {
        match version {
            500 => Self::Version500,
            555 => Self::Version555,
            247 | 290 | 481 => Self::NativeFloat,
            _ => Self::Legacy,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum Bytes<'a> {
    Borrowed(&'a [u8]),
    /// Most strings that scripts build are layer names and numbers. These
    /// need no allocation, and a `Value` is no larger for them.
    Short {
        len: u8,
        bytes: [u8; SHORT],
    },
    Owned(Rc<Vec<u8>>),
}

const SHORT: usize = 22;

impl PartialEq for Bytes<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}

impl Bytes<'_> {
    pub(super) fn get(&self) -> &[u8] {
        match self {
            Self::Borrowed(bytes) => bytes,
            Self::Short { len, bytes } => &bytes[..usize::from(*len).min(SHORT)],
            Self::Owned(bytes) => bytes,
        }
    }
}

impl<'a> Bytes<'a> {
    pub(super) fn owned(bytes: Vec<u8>) -> Result<Self, Fault> {
        if bytes.len() > MAX_TEXT {
            return Err(Fault::Invalid("string exceeds the byte limit"));
        }
        Ok(Self::short(&bytes, b"").unwrap_or_else(|| Self::Owned(Rc::new(bytes))))
    }

    /// Both parts in one short string, if they fit.
    fn short(left: &[u8], right: &[u8]) -> Option<Self> {
        let mut bytes = [0; SHORT];
        let len = left.len().checked_add(right.len())?;
        let (head, tail) = bytes.get_mut(..len)?.split_at_mut(left.len());
        head.copy_from_slice(left);
        tail.copy_from_slice(right);
        Some(Self::Short {
            len: len as u8,
            bytes,
        })
    }

    /// The number in decimal.
    fn decimal(value: i64) -> Self {
        let mut digits = [0; SHORT];
        let mut start = SHORT;
        let mut rest = value.unsigned_abs();
        loop {
            start -= 1;
            digits[start] = b'0' + (rest % 10) as u8;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        if value < 0 {
            start -= 1;
            digits[start] = b'-';
        }
        let len = SHORT - start;
        digits.copy_within(start.., 0);
        Self::Short {
            len: len as u8,
            bytes: digits,
        }
    }

    pub(super) fn join(&self, rhs: &Self) -> Result<Self, Fault> {
        let left = self.get();
        let right = rhs.get();
        if let Some(short) = Self::short(left, right) {
            return Ok(short);
        }
        let len = left
            .len()
            .checked_add(right.len())
            .filter(|&len| len <= MAX_TEXT)
            .ok_or(Fault::Invalid("string exceeds the byte limit"))?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(Fault::Allocation)?;
        bytes.extend_from_slice(left);
        bytes.extend_from_slice(right);
        Self::owned(bytes)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value<'a> {
    Integer(i64),
    Float(f64),
    String(Bytes<'a>),
}

/// A command result lives only until the actual destination type is known.
pub(super) enum WriteValue<'a> {
    Value(Value<'a>),
    Math(crate::math::Result),
}

impl<'a> From<Value<'a>> for WriteValue<'a> {
    fn from(value: Value<'a>) -> Self {
        Self::Value(value)
    }
}

impl From<crate::math::Result> for WriteValue<'_> {
    fn from(value: crate::math::Result) -> Self {
        Self::Math(value)
    }
}

impl<'a> WriteValue<'a> {
    pub(super) fn int_at(&self, rules: NumericRules) -> Result<i64, Fault> {
        match self {
            Self::Value(value) => value.int_at(rules),
            Self::Math(value) => value
                .integer
                .map(Ok)
                .unwrap_or_else(|| Value::Float(value.float).int_at(rules)),
        }
    }

    pub(super) fn float(&self) -> Result<f64, Fault> {
        match self {
            Self::Value(value) => value.float(),
            Self::Math(value) => Ok(value.float),
        }
    }

    pub(super) fn string(self) -> Result<Bytes<'a>, Fault> {
        match self {
            Self::Value(value) => value.string(),
            Self::Math(value) => Value::Float(value.float).string(),
        }
    }
}

impl<'a> Value<'a> {
    pub(super) const EMPTY: Self = Self::String(Bytes::Borrowed(b""));

    pub(super) fn string(self) -> Result<Bytes<'a>, Fault> {
        match self {
            Self::String(value) => Ok(value),
            Self::Integer(value) => Ok(Bytes::decimal(value)),
            Self::Float(value) => Bytes::owned(value.to_string().into_bytes()),
        }
    }

    pub(super) fn int(&self) -> Result<i64, Fault> {
        match self {
            Self::Integer(value) => Ok(*value),
            Self::Float(value) => Ok(*value as i64),
            Self::String(_) => Err(Fault::Invalid("integer operand")),
        }
    }

    /// The integer a native command handler stores for an operand in every
    /// version: a float goes through FISTP.
    pub(super) fn fistp_int(&self) -> Result<i64, Fault> {
        match self {
            Self::Float(value) => Ok(fistp(*value)),
            _ => self.int(),
        }
    }

    /// The integer an integer consumer receives. Native builds convert a
    /// floating value with FISTP, as their integer-result entries do.
    pub(super) fn int_at(&self, rules: NumericRules) -> Result<i64, Fault> {
        if rules != NumericRules::Legacy {
            self.fistp_int()
        } else {
            self.int()
        }
    }

    pub(super) fn float(&self) -> Result<f64, Fault> {
        match self {
            Self::Integer(value) => Ok(*value as f64),
            Self::Float(value) => Ok(*value),
            Self::String(_) => Err(Fault::Invalid("numeric operand")),
        }
    }

    pub(super) fn converted_number(self) -> Self {
        let Self::String(bytes) = self else {
            return self;
        };
        let text = std::str::from_utf8(bytes.get()).unwrap_or_default().trim();
        if let Ok(value) = text.parse::<i64>() {
            Self::Integer(value)
        } else if let Ok(value) = text.parse::<f64>() {
            Self::Float(value)
        } else {
            Self::Integer(0)
        }
    }

    fn number_555(self) -> Result<Self, Fault> {
        if let Self::String(bytes) = &self
            && let Some(input) = bytes.get().strip_prefix(b"0x")
        {
            let mut value = 0u64;
            let mut digits = 0;
            for digit in input.iter().copied().take_while(u8::is_ascii_hexdigit) {
                if digits == 16 {
                    return Err(Fault::Invalid(
                        "number hexadecimal prefix exceeds 16 digits",
                    ));
                }
                let digit = match digit {
                    b'0'..=b'9' => digit - b'0',
                    _ => digit.to_ascii_lowercase() - b'a' + 10,
                };
                value = (value << 4) | u64::from(digit);
                digits += 1;
            }
            if digits == 0 {
                return Err(Fault::Invalid("number hexadecimal prefix has no digits"));
            }
            return Ok(Self::Integer(value as i64));
        }
        Ok(self.converted_number())
    }

    pub(super) fn integer_number(self) -> Self {
        let Self::String(bytes) = self else {
            return self;
        };
        let mut input = bytes
            .get()
            .iter()
            .copied()
            .skip_while(|byte| matches!(byte, b' ' | b'\t'..=b'\r'))
            .peekable();
        let negative = input.peek() == Some(&b'-');
        if matches!(input.peek(), Some(b'-' | b'+')) {
            input.next();
        }
        let mut value = 0i64;
        for byte in input.take_while(u8::is_ascii_digit) {
            value = value.wrapping_mul(10).wrapping_add(i64::from(byte - b'0'));
        }
        Self::Integer(if negative {
            value.wrapping_neg()
        } else {
            value
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Selection {
    Scalar,
    Array,
    Cell(Indices),
}

/// Array indices. Nearly every reference has one or two, and scripts make
/// thousands of them per frame, so those need no allocation.
#[derive(Clone, Debug)]
pub(super) enum Indices {
    One([i64; 1]),
    Two([i64; 2]),
    Many(Vec<i64>),
}

impl Indices {
    pub(super) fn as_slice(&self) -> &[i64] {
        match self {
            Self::One(index) => index,
            Self::Two(indices) => indices,
            Self::Many(indices) => indices,
        }
    }

    fn prepend(&mut self, index: i64) -> Result<(), Fault> {
        *self = match self {
            Self::Many(indices) if indices.is_empty() => Self::One([index]),
            Self::One([last]) => Self::Two([index, *last]),
            Self::Two([middle, last]) => {
                let mut indices = Vec::new();
                indices.try_reserve(3).map_err(Fault::Allocation)?;
                indices.extend([index, *middle, *last]);
                Self::Many(indices)
            }
            Self::Many(indices) => {
                indices.try_reserve(1).map_err(Fault::Allocation)?;
                indices.insert(0, index);
                return Ok(());
            }
        };
        Ok(())
    }
}

impl std::ops::Deref for Indices {
    type Target = [i64];

    fn deref(&self) -> &[i64] {
        self.as_slice()
    }
}

impl PartialEq for Indices {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl From<[i64; 1]> for Indices {
    fn from(index: [i64; 1]) -> Self {
        Self::One(index)
    }
}

impl From<[i64; 2]> for Indices {
    fn from(indices: [i64; 2]) -> Self {
        Self::Two(indices)
    }
}

impl From<Vec<i64>> for Indices {
    fn from(indices: Vec<i64>) -> Self {
        Self::Many(indices)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Place {
    pub(super) slot: u16,
    pub(super) prefix: u8,
    pub(super) selection: Selection,
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) enum Operand<'a> {
    Value(Value<'a>),
    Place(Place),
    IndexBase(u8, u16),
}

#[derive(Default)]
struct Stack<'a> {
    inline: [Option<Operand<'a>>; 3],
    overflow: Vec<Operand<'a>>,
    len: usize,
}

impl<'a> Stack<'a> {
    fn push(&mut self, operand: Operand<'a>) -> Result<(), Fault> {
        if let Some(slot) = self.inline.get_mut(self.len) {
            *slot = Some(operand);
        } else {
            self.overflow.try_reserve(1).map_err(Fault::Allocation)?;
            self.overflow.push(operand);
        }
        self.len += 1;
        Ok(())
    }

    fn pop(&mut self) -> Result<Operand<'a>, Fault> {
        self.len = self
            .len
            .checked_sub(1)
            .ok_or(Fault::Invalid("expression operand stack"))?;
        match self.inline.get_mut(self.len) {
            Some(slot) => slot.take(),
            None => self.overflow.pop(),
        }
        .ok_or(Fault::Invalid("expression operand stack"))
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl<'a> Operand<'a> {
    /// The value the evaluator pushes onto `lane` for this operand.
    pub(super) fn pushed(
        self,
        rules: NumericRules,
        lane: Lane,
        read: impl FnMut(&Place) -> Result<Value<'a>, Fault>,
    ) -> Result<Value<'a>, Fault> {
        Ok(lane.push(rules, self.value(read)?))
    }

    pub(super) fn value(
        self,
        mut read: impl FnMut(&Place) -> Result<Value<'a>, Fault>,
    ) -> Result<Value<'a>, Fault> {
        match self {
            Self::Value(value) => Ok(value),
            Self::Place(place) => read(&place),
            Self::IndexBase(..) => Err(Fault::Invalid("unclosed array reference")),
        }
    }

    pub(super) fn place(self) -> Result<Place, Fault> {
        match self {
            Self::Place(place) => Ok(place),
            _ => Err(Fault::Invalid("assignment destination")),
        }
    }
}

/// One of the native evaluator's two stacks. Each operand is converted as
/// it is pushed: FISTP truncation onto the integer stack, FILD onto the
/// floating one. The mode byte picks the stack at the top level; array
/// indices always use the integer stack. Every build sets mode 1 or 3 for
/// the integer stack and mode 2, or 4 in 481, 500 and 555, for the floating
/// one. No entry sets mode 0.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Lane {
    Integer,
    Float,
}

impl Lane {
    /// The stack an argument of this YBN type is evaluated on. The original
    /// picks its entry from tables indexed by the type: types 1 and 3 hold
    /// integer-stack entries, 2 and 4 floating ones (290 `0x6DF6DC`, 481
    /// `0x8096A4`). The type-0 slot holds no entry, so the original calls
    /// address 0; this evaluates it on the integer stack instead.
    pub(super) const fn for_type(value_type: u8) -> Self {
        if matches!(value_type, 2 | 4) {
            Self::Float
        } else {
            Self::Integer
        }
    }

    /// The value as this stack holds it.
    pub(super) fn convert(self, value: Value<'_>) -> Value<'_> {
        match (self, value) {
            (Self::Integer, Value::Float(value)) => Value::Integer(fistp(value)),
            (Self::Float, Value::Integer(value)) => Value::Float(value as f64),
            (_, value) => value,
        }
    }

    fn push(self, rules: NumericRules, value: Value<'_>) -> Value<'_> {
        if rules == NumericRules::Legacy {
            value
        } else {
            self.convert(value)
        }
    }
}

/// Evaluates on the integer stack, which assignment destinations and YSVR
/// string initializers use. Declarations call the original's fixed mode-1
/// entry and LET the entry for the destination's type (290 `0x42d6e4`,
/// `0x42ee3c`); a destination holds only its variable at the top level, so
/// only its indices are evaluated. String initializers call the mode-3
/// entry (290 `0x438104`, 481 `0x453864`).
pub(super) fn evaluate<'a>(
    precision: Precision,
    rules: NumericRules,
    bytes: &'a [u8],
    read: impl FnMut(&Place) -> Result<Value<'a>, Fault>,
) -> Result<Operand<'a>, Fault> {
    evaluate_mode(precision, rules, Lane::Integer, bytes, read)
}

/// Evaluates a postfix expression with `lane` at the top level. A bare
/// variable reference is returned as its place, unread; the caller pushes
/// it with [`Operand::pushed`].
///
/// The large stack frame stays out of the way of [`plain`] expressions.
#[inline(never)]
pub(super) fn evaluate_mode<'a>(
    precision: Precision,
    rules: NumericRules,
    lane: Lane,
    bytes: &'a [u8],
    mut read: impl FnMut(&Place) -> Result<Value<'a>, Fault>,
) -> Result<Operand<'a>, Fault> {
    let version_500 = rules == NumericRules::Version500;
    // Native operands match the stack, so floating arithmetic happens only
    // on the floating stack and follows its handlers.
    let native_float_ops = rules != NumericRules::Legacy;
    let mut stack = Stack::default();
    let mut tokens = Expression::new(bytes);
    let mut index_depth = 0;
    let top = lane;
    while let Some(token) = tokens.next() {
        let lane = if index_depth > 0 { Lane::Integer } else { top };
        let operand = match token.map_err(|_| Fault::Invalid("expression framing"))? {
            Token::Integer(value) => Operand::Value(Value::Integer(value)),
            Token::Float(value) => Operand::Value(Value::Float(value)),
            Token::String { bytes, .. } => Operand::Value(Value::String(string_literal(bytes)?)),
            Token::Variable { form, prefix, slot } => match form {
                VariableForm::IndexBase => {
                    index_depth += 1;
                    Operand::IndexBase(prefix, slot)
                }
                VariableForm::Scalar | VariableForm::Array => Operand::Place(Place {
                    prefix,
                    slot,
                    selection: if form == VariableForm::Scalar {
                        Selection::Scalar
                    } else {
                        Selection::Array
                    },
                }),
            },
            Token::Operator(",") => continue,
            Token::Operator("index") => {
                let mut indices = Indices::Many(Vec::new());
                loop {
                    match stack.pop()? {
                        Operand::IndexBase(prefix, slot) => {
                            index_depth -= 1;
                            break Operand::Place(Place {
                                prefix,
                                slot,
                                selection: Selection::Cell(indices),
                            });
                        }
                        operand => {
                            indices.prepend(operand.pushed(rules, lane, &mut read)?.int()?)?;
                        }
                    }
                }
            }
            Token::Operator(op @ ("neg" | "number" | "string")) => {
                let arg = stack.pop()?.pushed(rules, lane, &mut read)?;
                Operand::Value(match op {
                    "neg" => match arg {
                        Value::Integer(value) => Value::Integer(value.wrapping_neg()),
                        _ => Value::Float(-arg.float()?),
                    },
                    "number" if version_500 => arg.integer_number(),
                    "number" if rules == NumericRules::Version555 => arg.number_555()?,
                    "number" => arg.converted_number(),
                    // The floating handler formats with sprintf("%f").
                    _ => Value::String(match arg {
                        Value::Float(value) if native_float_ops => {
                            Bytes::owned(crt_fixed(value).into_bytes())?
                        }
                        arg => arg.string()?,
                    }),
                })
            }
            Token::Operator(op) => {
                let rhs = stack.pop()?.pushed(rules, lane, &mut read)?;
                let lhs = stack.pop()?.pushed(rules, lane, &mut read)?;
                Operand::Value(binary(precision, native_float_ops, op, lhs, rhs)?)
            }
            Token::Raw { opcode, .. } => return Err(Fault::Token(opcode)),
        };
        let operand = match operand {
            Operand::Value(value) => Operand::Value(lane.push(rules, value)),
            operand => operand,
        };
        if stack.is_empty() && tokens.is_empty() {
            return Ok(operand);
        }
        // An operand needs at least one framed token in the argument.
        stack.push(operand)?;
    }
    let result = stack.pop()?;
    if !stack.is_empty() {
        return Err(Fault::Invalid("expression result"));
    }
    Ok(result)
}

/// `sprintf("%f")` as the engines' MSVC runtime writes it. The runtime keeps
/// 17 significant digits, then rounds that decimal text half away from zero
/// to six places. An exact -0 loses its sign, while a negative value that
/// rounds to zero keeps it. Values of 1e121 and above overflow the original's
/// 128-byte buffer; the whole text is returned here.
fn crt_fixed(value: f64) -> String {
    if value.is_nan() {
        // The x87 indefinite NaN prints as -1.#IND00. Other negative NaNs
        // are inferred to print as -1.#QNAN0.
        return if value.to_bits() == 0xfff8_0000_0000_0000 {
            "-1.#IND00"
        } else if value.is_sign_negative() {
            "-1.#QNAN0"
        } else {
            "1.#QNAN0"
        }
        .to_owned();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-1.#INF00" } else { "1.#INF00" }.to_owned();
    }
    // The digits of |value| × 10^6, rounded to an integer.
    let mut scaled = Vec::new();
    if value != 0.0 {
        let text = format!("{:.16e}", value.abs());
        let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
        let kept = exponent.parse::<i32>().unwrap_or(0) + 7;
        let digit = |index: i32| {
            usize::try_from(index)
                .ok()
                .and_then(|index| digits.get(index))
                .copied()
                .unwrap_or(b'0')
        };
        scaled.extend((0..kept.max(0)).map(digit));
        if kept >= 0 && digit(kept) >= b'5' {
            let carry = scaled.iter().rposition(|&digit| digit != b'9');
            for digit in &mut scaled[carry.map_or(0, |index| index + 1)..] {
                *digit = b'0';
            }
            match carry {
                Some(index) => scaled[index] += 1,
                None => scaled.insert(0, b'1'),
            }
        }
    }
    let width = scaled.len().max(7);
    let mut text = String::with_capacity(width + 2);
    if value < 0.0 {
        text.push('-');
    }
    text.extend(std::iter::repeat_n('0', width - scaled.len()));
    text.extend(scaled.iter().map(|&digit| char::from(digit)));
    text.insert(text.len() - 6, '.');
    text
}

fn string_literal(bytes: &[u8]) -> Result<Bytes<'_>, Fault> {
    if !bytes.windows(2).any(|pair| pair == b"\\\\") {
        return Ok(Bytes::Borrowed(bytes));
    }
    let mut value = Vec::new();
    value
        .try_reserve_exact(bytes.len())
        .map_err(Fault::Allocation)?;
    let mut cursor = 0;
    while let Some(&byte) = bytes.get(cursor) {
        value.push(byte);
        cursor += 1;
        if let Some(&next) = bytes.get(cursor) {
            if matches!(byte, 0x81..=0x9f | 0xe0..=0xfc) {
                value.push(next);
                cursor += 1;
            } else if byte == b'\\' && next == b'\\' {
                cursor += 1;
            }
        }
    }
    Bytes::owned(value)
}

/// What [`evaluate_mode`] gives for one operand, or for integers alone, which
/// is nearly every expression. Without an operand stack to move values
/// through this takes a fraction of the time. Anything else, and any error,
/// is left to the caller, who evaluates it again. A string initializer must
/// not try this first: it can read other initializers, and reading each twice
/// doubles the work with every level.
#[inline]
pub(super) fn plain<'a>(
    rules: NumericRules,
    lane: Lane,
    bytes: &'a [u8],
    mut read: impl FnMut(&Place) -> Result<Value<'a>, Fault>,
) -> Option<Operand<'a>> {
    let mut numbers = [0; 6];
    let mut len = 0;
    // The open array references, and how many numbers came before each.
    let mut bases = [(0, 0, 0); 2];
    let mut depth = 0;
    let mut rest = bytes;
    loop {
        let (&[opcode, low, high], after) = rest.split_first_chunk()?;
        let size = usize::from(u16::from_le_bytes([low, high]));
        let (payload, after) = after.split_at_checked(size)?;
        rest = after;
        let place = match (opcode, payload) {
            (b'H', &[prefix, a, b]) => Some(Place {
                prefix,
                slot: u16::from_le_bytes([a, b]),
                selection: Selection::Scalar,
            }),
            (b'V', &[prefix, a, b]) => {
                *bases.get_mut(depth)? = (prefix, u16::from_le_bytes([a, b]), len);
                depth += 1;
                continue;
            }
            (b',', []) => continue,
            (b')', [0]) => {
                depth = depth.checked_sub(1)?;
                let (prefix, slot, from) = bases[depth];
                let indices = match *numbers.get(from..len)? {
                    [index] => Indices::One([index]),
                    [row, column] => Indices::Two([row, column]),
                    _ => return None,
                };
                len = from;
                Some(Place {
                    prefix,
                    slot,
                    selection: Selection::Cell(indices),
                })
            }
            _ => None,
        };
        let alone = rest.is_empty() && len == 0 && depth == 0;
        let number = if let Some(place) = place {
            if alone {
                return Some(Operand::Place(place));
            }
            match read(&place) {
                Ok(Value::Integer(value)) => value,
                _ => return None,
            }
        } else {
            match (opcode, payload) {
                (b'B', &[a]) => i64::from(a as i8),
                (b'W', &[a, b]) => i64::from(i16::from_le_bytes([a, b])),
                (b'I', &[a, b, c, d]) => i64::from(i32::from_le_bytes([a, b, c, d])),
                (b'L', payload) => i64::from_le_bytes(payload.try_into().ok()?),
                (b'M', [delimiter @ (b'"' | b'\''), text @ .., end])
                    if alone && delimiter == end =>
                {
                    let text = string_literal(text).ok()?;
                    return Some(Operand::Value(Value::String(text)));
                }
                (_, []) if lane == Lane::Integer => {
                    let from = depth.checked_sub(1).map_or(0, |base| bases[base].2);
                    let &[.., a, b] = numbers.get(from..len)? else {
                        return None;
                    };
                    len -= 2;
                    integers(opcode, a, b)?
                }
                _ => return None,
            }
        };
        if rest.is_empty() {
            let value = lane.push(rules, Value::Integer(number));
            return (len == 0 && depth == 0).then_some(Operand::Value(value));
        }
        *numbers.get_mut(len)? = number;
        len += 1;
    }
}

/// What [`binary`] gives for two integers, for the operators that scripts use
/// most.
fn integers(opcode: u8, a: i64, b: i64) -> Option<i64> {
    Some(match opcode {
        b'+' => a.wrapping_add(b),
        b'-' => a.wrapping_sub(b),
        b'*' => a.wrapping_mul(b),
        b'=' => i64::from(a == b),
        b'!' => i64::from(a != b),
        b'<' => i64::from(a < b),
        b'>' => i64::from(a > b),
        b'S' => i64::from(a <= b),
        b'Z' => i64::from(a >= b),
        b'&' => i64::from(a != 0 && b != 0),
        b'|' => i64::from(a != 0 || b != 0),
        _ => return None,
    })
}

pub(super) fn binary<'a>(
    precision: Precision,
    native_float_ops: bool,
    op: &'static str,
    lhs: Value<'a>,
    rhs: Value<'a>,
) -> Result<Value<'a>, Fault> {
    match op {
        "==" | "!=" | "<" | ">" | "<=" | ">=" => {
            use Ordering::{Equal, Greater, Less};
            let order = match (&lhs, &rhs) {
                (Value::String(a), Value::String(b)) => Some(a.get().cmp(b.get())),
                (Value::Integer(a), Value::Integer(b)) => Some(a.cmp(b)),
                _ => lhs.float()?.partial_cmp(&rhs.float()?),
            };
            let result = match op {
                // An unordered x87 compare sets ZF and CF, so the native
                // floating handlers count NaN as both equal and less.
                _ if order.is_none() && native_float_ops => matches!(op, "==" | "<" | "<="),
                "==" => order == Some(Equal),
                "!=" => order != Some(Equal),
                "<" => order == Some(Less),
                ">" => order == Some(Greater),
                "<=" => matches!(order, Some(Less | Equal)),
                _ => matches!(order, Some(Greater | Equal)),
            };
            Ok(Value::Integer(i64::from(result)))
        }
        "&&" | "||" => {
            // The float evaluator compares its operands with zero before
            // IF converts the result to an integer. No sample evidence covers
            // NaN. It counts as zero here, on the inference that the x87
            // compare branches on ZF, which an unordered result also sets.
            let nonzero = |value: &Value<'_>| value.float().map(|n| n != 0.0 && !n.is_nan());
            let a = nonzero(&lhs)?;
            let b = nonzero(&rhs)?;
            let result = if op == "&&" { a && b } else { a || b };
            Ok(Value::Integer(i64::from(result)))
        }
        // Like %, the floating handlers pop the right operand and leave
        // the left one unchanged.
        "&" | "|" | "^" if native_float_ops && matches!(lhs, Value::Float(_)) => Ok(lhs),
        "&" | "|" | "^" => {
            let a = lhs.int()?;
            let b = rhs.int()?;
            let value = match op {
                "&" => a & b,
                "|" => a | b,
                _ => a ^ b,
            };
            Ok(Value::Integer(value))
        }
        "+" | "-" | "*" | "/" | "%" => match (lhs, rhs) {
            (Value::String(a), Value::String(b)) if op == "+" => Ok(Value::String(a.join(&b)?)),
            (Value::Integer(a), Value::Integer(b)) => {
                let value = match op {
                    "+" => a.wrapping_add(b),
                    "-" => a.wrapping_sub(b),
                    "*" => a.wrapping_mul(b),
                    "/" if b != 0 => a.wrapping_div(b),
                    "%" if b != 0 => a.wrapping_rem(b),
                    // The bytecode evaluator writes a zero result before
                    // calling its arithmetic helper for a nonzero divisor.
                    _ => 0,
                };
                Ok(Value::Integer(value))
            }
            (a, b) => {
                let a = a.float()?;
                let b = b.float()?;
                Ok(Value::Float(match op {
                    "+" => precision.add(a, b),
                    "-" => precision.sub(a, b),
                    "*" => precision.mul(a, b),
                    // The native zero test is unordered, so NaN also gives 0.
                    "/" if native_float_ops && (b == 0.0 || b.is_nan()) => 0.0,
                    "/" => precision.div(a, b),
                    _ if native_float_ops => a,
                    _ => a % b,
                }))
            }
        },
        _ => Err(Fault::Operator(op)),
    }
}

pub(super) fn compound<'a>(
    precision: Precision,
    rules: NumericRules,
    op: &'static str,
    lhs: Value<'a>,
    rhs: Value<'a>,
) -> Result<Value<'a>, Fault> {
    // Compound assignment calls the engine's handler for the destination's
    // type, not the expression operator.
    if matches!(op, "/" | "%") {
        // Every version's integer and floating /= and %= handlers keep the
        // destination for a zero divisor (Four-leaf 0x4122fc, 0x412364,
        // 0x4125dc, 0x412638). The floating test also catches NaN.
        let zero = match (&lhs, &rhs) {
            (Value::Integer(_), Value::Integer(divisor)) => *divisor == 0,
            (Value::Float(_), _) => {
                let divisor = rhs.float()?;
                divisor == 0.0 || divisor.is_nan()
            }
            _ => false,
        };
        if zero {
            return Ok(lhs);
        }
    }
    if op == "%"
        && let Value::Float(number) = lhs
    {
        // Unlike expression %, floating %= truncates both operands with
        // FISTP and stores the integer remainder as a double. A divisor
        // that converts to 0 crashes the engine in the integer remainder.
        // It keeps the destination, as a zero divisor does.
        let divisor = fistp(rhs.float()?);
        if divisor == 0 {
            return Ok(lhs);
        }
        return Ok(Value::Float(fistp(number).wrapping_rem(divisor) as f64));
    }
    if let ("&" | "|" | "^", Value::Float(number)) = (op, &lhs) {
        // The floating &=, |= and ^= handlers also truncate both operands
        // with FISTP and store the integer result as a double (Four-leaf
        // 0x4126f8, Eroge 0x413ab4, Erewhon 0x4295c8, euphoria 0x41ce2c,
        // disc 0x41cd30, Drapri 0x42360c).
        let (a, b) = (fistp(*number), fistp(rhs.float()?));
        let value = match op {
            "&" => a & b,
            "|" => a | b,
            _ => a ^ b,
        };
        return Ok(Value::Float(value as f64));
    }
    binary(
        precision,
        rules == NumericRules::Version500 && op != "%",
        op,
        lhs,
        rhs,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_strings_and_numbers_read_like_allocated_ones() {
        for value in [0, 7, -7, 10, -1200, i64::MAX, i64::MIN] {
            let text = Value::Integer(value).string().unwrap();
            assert_eq!(text.get(), value.to_string().as_bytes());
        }
        let long = [b'x'; SHORT + 1];
        for split in 0..=long.len() {
            for end in split..=long.len() {
                let (left, right) = (&long[..split], &long[split..end]);
                let joined = Bytes::Borrowed(left).join(&Bytes::Borrowed(right));
                let joined = joined.unwrap();
                assert_eq!(joined.get(), &long[..end]);
                assert_eq!(matches!(joined, Bytes::Owned(_)), end > SHORT);
                assert!(joined == Bytes::Borrowed(&long[..end]));
            }
        }
        assert_eq!(size_of::<Value<'_>>(), 24);
    }

    #[test]
    fn initializers_read_a_string_once() {
        // The variable may have such an initializer itself, and so on.
        let bytes = [
            &[b'H', 3, 0, b'$', 1, 0][..],
            &[b'M', 3, 0, b'"', b'x', b'"'],
            &[b'+', 0, 0],
        ]
        .concat();
        let mut reads = 0;
        let value = evaluate(Precision::Bits53, NumericRules::Legacy, &bytes, |_| {
            reads += 1;
            Ok(Value::String(Bytes::Borrowed(b"a")))
        });
        let text = Value::String(Bytes::Borrowed(b"ax"));
        assert_eq!(value.unwrap(), Operand::Value(text));
        assert_eq!(reads, 1);
    }

    #[test]
    fn plain_expressions_agree_with_the_operand_stack() {
        // A variable per slot: integers, a float, a string and a failure.
        fn read<'a>(place: &Place) -> Result<Value<'a>, Fault> {
            match (place.slot, &place.selection) {
                (9, _) => Err(Fault::Variable(9)),
                (8, _) => Ok(Value::Float(2.5)),
                (7, _) => Value::Integer(5).string().map(Value::String),
                (slot, Selection::Cell(cells)) => {
                    let sum = cells
                        .iter()
                        .fold(0i64, |sum, &cell| sum.wrapping_mul(31).wrapping_add(cell));
                    Ok(Value::Integer(sum.wrapping_add(i64::from(slot))))
                }
                (slot, _) => Ok(Value::Integer(i64::from(slot) - 3)),
            }
        }
        let mut seed = 0x9e37_79b9u32;
        let mut random = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize % below
        };
        let mut taken = 0;
        for _ in 0..200_000 {
            let mut bytes = Vec::new();
            for _ in 0..=random(9) {
                let slot = random(10) as u8;
                match random(12) {
                    0 | 1 => bytes.extend([b'H', 3, 0, b'@', slot, 0]),
                    2 | 3 => bytes.extend([b'B', 1, 0, slot.wrapping_sub(4)]),
                    4 => bytes.extend([b'W', 2, 0, slot, 0xff]),
                    5 => bytes.extend([b'V', 3, 0, b'@', slot, 0]),
                    6 => bytes.extend([b')', 1, 0, 0]),
                    7 => bytes.extend([b',', 0, 0]),
                    8 => bytes.extend([b'M', 3, 0, b'"', b'a', b'"']),
                    9 => bytes.extend([b"/%Ris^AO"[random(8)], 0, 0]),
                    _ => bytes.extend([b"+-*=!<>SZ&|"[random(11)], 0, 0]),
                }
            }
            if random(20) == 0 {
                bytes.pop();
            }
            for rules in [NumericRules::Legacy, NumericRules::Version555] {
                for lane in [Lane::Integer, Lane::Float] {
                    let Some(short) = plain(rules, lane, &bytes, read) else {
                        continue;
                    };
                    let full = evaluate_mode(Precision::Bits53, rules, lane, &bytes, read);
                    assert_eq!(short, full.unwrap(), "{}", bytes.escape_ascii());
                    taken += 1;
                }
            }
        }
        assert!(taken > 10_000, "{taken}");
    }

    #[test]
    fn the_short_way_for_integers_agrees_with_the_operators() {
        let numbers = [0, 1, -1, 2, 7, 1 << 53, i64::MAX, i64::MIN];
        for opcode in 0..=u8::MAX {
            let bytes = [opcode, 0, 0];
            let Some(Ok(Token::Operator(op))) = Expression::new(&bytes).next() else {
                assert_eq!(integers(opcode, 1, 2), None);
                continue;
            };
            for a in numbers {
                for b in numbers {
                    let Some(short) = integers(opcode, a, b) else {
                        continue;
                    };
                    for native in [false, true] {
                        let (a, b) = (Value::Integer(a), Value::Integer(b));
                        let full = binary(Precision::Bits53, native, op, a, b);
                        assert_eq!(full.unwrap(), Value::Integer(short), "{op}");
                    }
                }
            }
        }
    }

    #[test]
    fn number_rules_do_not_follow_arithmetic_precision() {
        let read = |_: &Place| panic!("unexpected variable");
        // 500's floating `number` handler leaves the result cell unwritten.
        // Pushing the integer conversion is the VM's own choice.
        for (precision, version_500, expected) in [
            (Precision::Bits53, true, Value::Float(12.0)),
            (Precision::Bits24, false, Value::Float(12.5)),
        ] {
            assert_eq!(
                evaluate_mode(
                    precision,
                    NumericRules::for_version(if version_500 { 500 } else { 290 }),
                    Lane::Float,
                    b"M\x06\0'12.5'i\0\0",
                    read
                )
                .unwrap()
                .value(read)
                .unwrap(),
                expected
            );
        }
    }

    #[test]
    fn compound_and_conversion_rules_do_not_select_arithmetic_precision() {
        for precision in [Precision::Bits24, Precision::Bits53] {
            for rules in [
                NumericRules::Legacy,
                NumericRules::NativeFloat,
                NumericRules::Version500,
            ] {
                let native = rules != NumericRules::Legacy;
                assert_eq!(
                    compound(precision, rules, "/", Value::Float(5.5), Value::Float(0.0)).unwrap(),
                    Value::Float(5.5)
                );
                let mut expression = b"F\x08\0".to_vec();
                expression.extend(5.5f64.to_le_bytes());
                expression.extend(b"F\x08\0");
                expression.extend(0.0f64.to_le_bytes());
                expression.extend(b"/\0\0");
                let read = |_: &Place| panic!("unexpected variable");
                assert_eq!(
                    evaluate_mode(precision, rules, Lane::Float, &expression, read)
                        .unwrap()
                        .value(read)
                        .unwrap(),
                    Value::Float(if rules != NumericRules::Legacy {
                        0.0
                    } else {
                        f64::INFINITY
                    })
                );
                assert_eq!(
                    compound(precision, rules, "%", Value::Float(5.5), Value::Float(2.0)).unwrap(),
                    Value::Float(1.0)
                );
                assert_eq!(
                    Value::Float(f64::INFINITY).int_at(rules).unwrap(),
                    if native { i64::MIN } else { i64::MAX }
                );
                assert_eq!(
                    compound(
                        precision,
                        rules,
                        "+",
                        Value::Float(1.0),
                        Value::Float(2f64.powi(-24))
                    )
                    .unwrap(),
                    Value::Float(if precision == Precision::Bits24 {
                        1.0
                    } else {
                        1.0 + 2f64.powi(-24)
                    })
                );
            }
        }
    }

    #[test]
    fn native_float_division_and_remainder_rules() {
        for (op, rhs, expected) in [
            ("/", 0.0, 0.0),
            ("/", -0.0, 0.0),
            ("/", f64::NAN, 0.0),
            ("%", 2.0, 5.5),
        ] {
            assert_eq!(
                binary(
                    Precision::Bits24,
                    true,
                    op,
                    Value::Float(5.5),
                    Value::Float(rhs)
                )
                .unwrap(),
                Value::Float(expected)
            );
        }
    }

    #[test]
    fn version_555_number_keeps_the_native_hexadecimal_prefix_and_signed_width() {
        for (text, expected) in [
            ("0xa08060", 0xa08060),
            ("0xABCDEFtail", 0xabcdef),
            ("0x0", 0),
            ("0x7fffffffffffffff", i64::MAX),
            ("0x8000000000000000", i64::MIN),
            ("0xffffffffffffffff", -1),
            ("0x12.5", 0x12),
        ] {
            assert_eq!(
                Value::String(Bytes::Borrowed(text.as_bytes()))
                    .number_555()
                    .unwrap(),
                Value::Integer(expected),
                "{text}"
            );
        }
        for text in ["0x", "0xg", "0x10000000000000000"] {
            assert!(
                Value::String(Bytes::Borrowed(text.as_bytes()))
                    .number_555()
                    .is_err(),
                "{text}"
            );
        }
    }

    #[test]
    fn version_500_number_reads_a_wrapping_decimal_integer_prefix() {
        for (text, expected) in [
            ("1.5", 1),
            ("  -12.75", -12),
            ("+12tail", 12),
            ("\t00123", 123),
            ("\u{b}12", 12),
            ("nan", 0),
            ("1e6", 1),
            ("", 0),
            ("9223372036854775808", i64::MIN),
            ("18446744073709551616", 0),
            ("-9223372036854775809", i64::MAX),
        ] {
            let mut expression = vec![b'M'];
            expression.extend(((text.len() + 2) as u16).to_le_bytes());
            expression.push(b'\'');
            expression.extend(text.as_bytes());
            expression.push(b'\'');
            expression.extend(b"i\0\0");
            let read = |_: &Place| panic!("unexpected variable");
            assert_eq!(
                evaluate(
                    Precision::Bits24,
                    NumericRules::Version500,
                    &expression,
                    read
                )
                .unwrap()
                .value(read)
                .unwrap(),
                Value::Integer(expected),
                "{text}"
            );
        }
    }

    #[test]
    fn compound_division_and_remainder_keep_the_destination_for_a_zero_divisor() {
        for rules in [
            NumericRules::Legacy,
            NumericRules::NativeFloat,
            NumericRules::Version500,
        ] {
            for op in ["/", "%"] {
                for zero in [0.0, -0.0, f64::NAN] {
                    let Value::Float(result) = compound(
                        Precision::Bits24,
                        rules,
                        op,
                        Value::Float(5.5),
                        Value::Float(zero),
                    )
                    .unwrap() else {
                        panic!("floating destination");
                    };
                    assert_eq!(result.to_bits(), 5.5f64.to_bits(), "5.5 {op}= {zero}");
                }
                // Outside 500 the right operand keeps its own type, so a
                // script's `@f /= 0` divides a float by the integer 0.
                for (lhs, expected) in [
                    (Value::Float(5.5), Value::Float(5.5)),
                    (Value::Integer(7), Value::Integer(7)),
                ] {
                    assert_eq!(
                        compound(Precision::Bits53, rules, op, lhs, Value::Integer(0)).unwrap(),
                        expected,
                        "{rules:?} {op}= 0"
                    );
                }
            }
            assert_eq!(
                compound(
                    Precision::Bits53,
                    rules,
                    "/",
                    Value::Integer(-7),
                    Value::Integer(2)
                )
                .unwrap(),
                Value::Integer(-3)
            );
        }
    }

    #[test]
    fn unproved_number_rule_keeps_its_previous_53_bit_behavior() {
        let read = |_: &Place| panic!("unexpected read");
        assert_eq!(
            evaluate_mode(
                Precision::Bits53,
                NumericRules::NativeFloat,
                Lane::Float,
                b"M\x05\0'1.5'i\0\0",
                read
            )
            .unwrap()
            .value(read)
            .unwrap(),
            Value::Float(1.5)
        );
    }

    #[test]
    fn compound_float_remainder_matches_the_native_handlers() {
        // Results of the original %= handlers of 247, 290, 481, 500 and
        // 555, called on these operands. The fractional divisors crash the
        // engine in its integer remainder; they keep the destination.
        for (lhs, rhs, expected) in [
            (7.75, 2.0, 1.0f64),
            (-7.75, 2.0, -1.0),
            (7.75, -2.0, 1.0),
            (7.75, 3.9, 1.0),
            (-0.0, 2.0, 0.0),
            (123_456_789_012.9, -3.9, 0.0),
            (f64::NAN, 2.0, 0.0),
            (f64::INFINITY, 2.0, 0.0),
            (-1e300, 2.0, 0.0),
            (7.75, f64::INFINITY, 7.0),
            // 2^63 converts to i64::MIN, not i64::MAX, and MIN % -1 is 0.
            (-(2f64.powi(63)), 2f64.powi(63), 0.0),
            (-(2f64.powi(63)), -1.0, 0.0),
            (7.75, 0.0, 7.75),
            (7.75, -0.0, 7.75),
            (7.75, f64::NAN, 7.75),
            (7.75, 0.999, 7.75),
            (7.75, -0.5, 7.75),
            (7.75, f64::from_bits(1), 7.75),
        ] {
            for rules in [
                NumericRules::Legacy,
                NumericRules::NativeFloat,
                NumericRules::Version500,
            ] {
                let Value::Float(result) = compound(
                    Precision::Bits24,
                    rules,
                    "%",
                    Value::Float(lhs),
                    Value::Float(rhs),
                )
                .unwrap() else {
                    panic!("floating destination");
                };
                assert_eq!(result.to_bits(), expected.to_bits(), "{lhs} %= {rhs}");
            }
        }
    }

    #[test]
    fn proved_float_rules_do_not_leak_into_legacy_index_expressions() {
        let mut expression = b"V\x03\0@\0\x80F\x08\0".to_vec();
        expression.extend(5.5f64.to_le_bytes());
        expression.extend(b"F\x08\0");
        expression.extend(2.0f64.to_le_bytes());
        expression.extend(b"%\0\0)\x01\0\0");
        let place = evaluate_mode(
            Precision::Bits53,
            NumericRules::NativeFloat,
            Lane::Integer,
            &expression,
            |_| panic!("unexpected read"),
        )
        .unwrap()
        .place()
        .unwrap();
        assert_eq!(place.selection, Selection::Cell([1].into()));
    }

    fn value(bytes: &[u8]) -> Value<'_> {
        let no_refs = |_: &Place| panic!("unexpected variable");
        evaluate(Precision::Bits53, NumericRules::Legacy, bytes, |_| {
            panic!("unexpected variable")
        })
        .unwrap()
        .value(no_refs)
        .unwrap()
    }

    #[test]
    fn native_numeric_modes_apply_before_each_operation() {
        let expression =
            b"L\x08\0\x05\0\0\0\0\0\0\0L\x08\0\x02\0\0\0\0\0\0\0/\0\0F\x08\0\0\0\0\0\0\0\xe0?+\0\0";
        let read = |_: &Place| panic!("unexpected variable");
        for (lane, expected) in [
            (Lane::Integer, Value::Integer(2)),
            (Lane::Float, Value::Float(3.0)),
        ] {
            assert_eq!(
                evaluate_mode(
                    Precision::Bits24,
                    NumericRules::Version500,
                    lane,
                    expression,
                    read
                )
                .unwrap()
                .value(read)
                .unwrap(),
                expected
            );
        }
        let mut expression = b"F\x08\0".to_vec();
        expression.extend(0.9f64.to_le_bytes());
        expression.extend_from_within(..);
        expression.extend(b"+\0\0");
        assert_eq!(
            evaluate_mode(
                Precision::Bits24,
                NumericRules::Version500,
                Lane::Integer,
                &expression,
                read
            )
            .unwrap()
            .value(read)
            .unwrap(),
            Value::Integer(0)
        );
    }

    #[test]
    fn native_array_indices_use_the_integer_stack() {
        let mut expression = b"V\x03\0@\0\x80F\x08\0".to_vec();
        expression.extend(0.9f64.to_le_bytes());
        expression.extend(b"F\x08\0");
        expression.extend(0.9f64.to_le_bytes());
        expression.extend(b"+\0\0)\x01\0\0");
        for (precision, rules, index) in [
            (Precision::Bits24, NumericRules::Version500, 0),
            (Precision::Bits53, NumericRules::NativeFloat, 0),
            (Precision::Bits53, NumericRules::Legacy, 1),
        ] {
            for lane in [Lane::Integer, Lane::Float] {
                let read = |_: &Place| panic!("unexpected read");
                let place = evaluate_mode(precision, rules, lane, &expression, read)
                    .unwrap()
                    .place()
                    .unwrap();
                assert_eq!(
                    place.selection,
                    Selection::Cell([index].into()),
                    "{rules:?}"
                );
            }
        }
    }

    #[test]
    fn floating_bitwise_operators_keep_the_left_operand() {
        let mut fraction = b"F\x08\0".to_vec();
        fraction.extend(7.75f64.to_le_bytes());
        fraction.extend(b"W\x02\0\x02\0");
        let integers = b"W\x02\0\x06\0W\x02\0\x03\0".to_vec();
        // 7.75 truncates to 7, and 7 op 2 equals 6 op 3 for each operator.
        for (op, integer) in [(b'A', 2), (b'O', 7), (b'^', 5)] {
            for (rules, lane, lhs, expected) in [
                (
                    NumericRules::NativeFloat,
                    Lane::Float,
                    &fraction,
                    Value::Float(7.75),
                ),
                (
                    NumericRules::Version500,
                    Lane::Float,
                    &fraction,
                    Value::Float(7.75),
                ),
                (
                    NumericRules::NativeFloat,
                    Lane::Float,
                    &integers,
                    Value::Float(6.0),
                ),
                (
                    NumericRules::NativeFloat,
                    Lane::Integer,
                    &fraction,
                    Value::Integer(integer),
                ),
                (
                    NumericRules::Version500,
                    Lane::Integer,
                    &integers,
                    Value::Integer(integer),
                ),
                (
                    NumericRules::Legacy,
                    Lane::Float,
                    &integers,
                    Value::Integer(integer),
                ),
                (
                    NumericRules::Legacy,
                    Lane::Float,
                    &fraction,
                    Value::Integer(integer),
                ),
            ] {
                let mut expression = lhs.clone();
                expression.extend([op, 0, 0]);
                let read = |_: &Place| panic!("unexpected read");
                assert_eq!(
                    evaluate_mode(Precision::Bits53, rules, lane, &expression, read)
                        .unwrap()
                        .value(read)
                        .unwrap(),
                    expected,
                    "{} {rules:?} {lane:?}",
                    char::from(op)
                );
            }
        }
    }

    #[test]
    fn floating_compound_bitwise_truncates_both_operands() {
        // FISTP gives 7 and 2, or the indefinite integer for NaN.
        for rules in [
            NumericRules::Legacy,
            NumericRules::NativeFloat,
            NumericRules::Version500,
        ] {
            for (op, lhs, expected) in [
                ("&", 7.75, 2.0),
                ("|", 7.75, 7.0),
                ("^", 7.75, 5.0),
                ("|", f64::NAN, (i64::MIN | 2) as f64),
            ] {
                assert_eq!(
                    compound(
                        Precision::Bits53,
                        rules,
                        op,
                        Value::Float(lhs),
                        Value::Float(2.9)
                    )
                    .unwrap(),
                    Value::Float(expected),
                    "{op} {lhs} {rules:?}"
                );
            }
        }
    }

    #[test]
    fn floating_string_conversion_uses_percent_f_outside_legacy() {
        let mut expression = b"F\x08\0".to_vec();
        expression.extend(2.5f64.to_le_bytes());
        expression.extend(b"s\0\0");
        for (rules, expected) in [
            (NumericRules::NativeFloat, &b"2.500000"[..]),
            (NumericRules::Version500, b"2.500000"),
            (NumericRules::Legacy, b"2.5"),
        ] {
            let read = |_: &Place| panic!("unexpected read");
            let value = evaluate_mode(Precision::Bits53, rules, Lane::Float, &expression, read)
                .unwrap()
                .value(read)
                .unwrap();
            assert_eq!(value.string().unwrap().get(), expected, "{rules:?}");
        }
    }

    #[test]
    fn floating_string_conversion_matches_the_engine_runtime() {
        // Erewhon, euphoria (both builds) and Drapri gave these texts in
        // modes 2 and 4.
        let wide = |digits: &str, width: usize| format!("{digits:0<width$}.000000");
        for (number, expected) in [
            (0.0078125, "0.007813".to_owned()),
            (0.0390625, "0.039063".into()),
            (1.0078125, "1.007813".into()),
            (-0.0078125, "-0.007813".into()),
            (-1e-7, "-0.000000".into()),
            (-5e-7, "-0.000000".into()),
            (1e-6, "0.000001".into()),
            (1.5e-6, "0.000002".into()),
            (2.5e-6, "0.000003".into()),
            (-0.0, "0.000000".into()),
            (0.30000000000000004, "0.300000".into()),
            (0.99999999, "1.000000".into()),
            (1.99999999, "2.000000".into()),
            (0.0999999999, "0.100000".into()),
            (9.9999999, "10.000000".into()),
            (-0.9999999, "-1.000000".into()),
            (999999.9999999, "1000000.000000".into()),
            (12345678.9, "12345678.900000".into()),
            (123456789012.345, "123456789012.345000".into()),
            (1e21, wide("1", 22)),
            (1e120, wide("99999999999999998", 120)),
            (1e121, wide("1", 122)),
            (f64::NAN, "1.#QNAN0".into()),
            (f64::from_bits(0xfff8_0000_0000_0000), "-1.#IND00".into()),
            (f64::INFINITY, "1.#INF00".into()),
            (f64::NEG_INFINITY, "-1.#INF00".into()),
        ] {
            let mut expression = b"F\x08\0".to_vec();
            expression.extend(number.to_le_bytes());
            expression.extend(b"s\0\0");
            let read = |_: &Place| panic!("unexpected read");
            let value = evaluate_mode(
                Precision::Bits53,
                NumericRules::NativeFloat,
                Lane::Float,
                &expression,
                read,
            )
            .unwrap()
            .value(read)
            .unwrap();
            assert_eq!(
                value.string().unwrap().get(),
                expected.as_bytes(),
                "{number:e}"
            );
        }
    }

    #[test]
    fn variable_operands_convert_as_they_are_pushed() {
        // @1000 holds 7, @1001 holds 7.75 and @1005 holds NaN; a cell of
        // @1004 reads back as its index. The oracle gave "7.000000" (481,
        // 500, 555) and 2 (all six builds). 30 / @1001 and the NaN index
        // follow from FISTP truncation as the variable is pushed.
        fn run(lane: Lane, expression: &[u8]) -> Value<'_> {
            let read = |place: &Place| match (place.slot, &place.selection) {
                (1000, _) => Ok(Value::Integer(7)),
                (1001, _) => Ok(Value::Float(7.75)),
                (1005, _) => Ok(Value::Float(f64::NAN)),
                (1004, Selection::Cell(indices)) => Ok(Value::Integer(indices[0])),
                _ => panic!("unexpected read"),
            };
            evaluate_mode(
                Precision::Bits53,
                NumericRules::NativeFloat,
                lane,
                expression,
                read,
            )
            .unwrap()
            .value(read)
            .unwrap()
        }
        let var = |slot: u16| [b"H\x03\0@".as_slice(), &slot.to_le_bytes()].concat();
        let text = [var(1000), b"s\0\0".to_vec()].concat();
        assert_eq!(run(Lane::Float, &text).string().unwrap().get(), b"7.000000");
        let and = [var(1001), b"W\x02\0\x02\0A\0\0".to_vec()].concat();
        assert_eq!(run(Lane::Integer, &and), Value::Integer(2));
        let divide = [b"W\x02\0\x1e\0".to_vec(), var(1001), b"/\0\0".to_vec()].concat();
        assert_eq!(run(Lane::Integer, &divide), Value::Integer(4));
        let index = [
            b"V\x03\0@\xec\x03".to_vec(),
            var(1005),
            b")\x01\0\0".to_vec(),
        ]
        .concat();
        assert_eq!(run(Lane::Integer, &index), Value::Integer(i64::MIN));
    }

    #[test]
    fn floating_comparisons_treat_nan_as_equal_and_less() {
        // The oracle gave these results in all six builds on the floating
        // stack.
        let nan = [b"F\x08\0".as_slice(), &f64::NAN.to_le_bytes()].concat();
        let one = b"W\x02\0\x01\0".as_slice();
        for (op, rhs, native, legacy) in [
            (b'=', nan.as_slice(), 1, 0),
            (b'!', nan.as_slice(), 0, 1),
            (b'<', one, 1, 0),
            (b'S', one, 1, 0),
            (b'>', one, 0, 0),
            (b'Z', one, 0, 0),
        ] {
            for (rules, expected) in [
                (NumericRules::NativeFloat, Value::Float(f64::from(native))),
                (NumericRules::Version500, Value::Float(f64::from(native))),
                (NumericRules::Legacy, Value::Integer(legacy)),
            ] {
                let expression = [nan.as_slice(), rhs, &[op, 0, 0]].concat();
                let read = |_: &Place| panic!("unexpected read");
                assert_eq!(
                    evaluate_mode(Precision::Bits53, rules, Lane::Float, &expression, read)
                        .unwrap()
                        .value(read)
                        .unwrap(),
                    expected,
                    "{} {rules:?}",
                    char::from(op)
                );
            }
        }
    }

    #[test]
    fn native_integer_mode_uses_fistp_indefinite_for_invalid_floats() {
        for number in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            18_446_744_073_709_551_616.0,
        ] {
            let read = |_: &Place| panic!("unexpected read");
            let mut expression = b"F\x08\0".to_vec();
            expression.extend(number.to_le_bytes());
            assert_eq!(
                evaluate_mode(
                    Precision::Bits24,
                    NumericRules::Version500,
                    Lane::Integer,
                    &expression,
                    read
                )
                .unwrap()
                .value(read)
                .unwrap(),
                Value::Integer(i64::MIN)
            );
        }
    }

    #[test]
    fn sizes_the_expression_stack_from_its_tokens() {
        let mut bytes = b"B\x01\0\x03".repeat(12);
        bytes.extend(b"+\0\0".repeat(11));
        assert_eq!(value(&bytes), Value::Integer(36));
    }

    #[test]
    fn evaluates_integer_float_and_cp932_string_expressions() {
        assert_eq!(value(b"B\x01\0\x12B\x01\0\x03/\0\0"), Value::Integer(6));
        let mut bytes = b"B\x01\0\x06F\x08\0".to_vec();
        bytes.extend(0.5f64.to_le_bytes());
        bytes.extend(b"*\0\0");
        assert_eq!(value(&bytes), Value::Float(3.0));
        let Value::String(text) = value(b"M\x04\0\"\x82\xa0\"M\x04\0'\x82\xa2'+\0\0") else {
            panic!("expected a string");
        };
        assert_eq!(text.get(), b"\x82\xa0\x82\xa2");
    }

    #[test]
    fn integer_division_and_remainder_by_zero_produce_zero() {
        assert_eq!(
            value(b"B\x01\0\x05B\x01\0\x12B\x01\0\0/\0\0+\0\0"),
            Value::Integer(5)
        );
        assert_eq!(value(b"B\x01\0\x12B\x01\0\0%\0\0"), Value::Integer(0));
    }

    #[test]
    fn logical_operators_test_float_operands_before_truncation() {
        let half = Value::Float(0.5);
        let zero = Value::Float(-0.0);
        assert_eq!(half.int().unwrap(), 0);
        assert_eq!(
            binary(
                Precision::Bits53,
                false,
                "&&",
                half.clone(),
                Value::Float(-0.5)
            )
            .unwrap(),
            Value::Integer(1)
        );
        assert_eq!(
            binary(Precision::Bits53, false, "||", zero.clone(), half.clone()).unwrap(),
            Value::Integer(1)
        );
        assert_eq!(
            binary(Precision::Bits53, false, "&&", zero, half).unwrap(),
            Value::Integer(0)
        );
    }

    #[test]
    fn doubled_backslashes_respect_shift_jis_character_boundaries() {
        assert_eq!(string_literal(b"a\\\\b").unwrap().get(), b"a\\b");
        assert_eq!(string_literal(b"\x83\x5c\\").unwrap().get(), b"\x83\x5c\\");
    }
}
