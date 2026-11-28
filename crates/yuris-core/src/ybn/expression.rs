use super::{Error, Reader};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VariableForm {
    Scalar,
    IndexBase,
    Array,
}

#[derive(Debug, PartialEq)]
pub enum Token<'a> {
    Integer(i64),
    Float(f64),
    String {
        bytes: &'a [u8],
        delimiter: u8,
    },
    Variable {
        form: VariableForm,
        prefix: u8,
        slot: u16,
    },
    Operator(&'static str),
    Raw {
        opcode: u8,
        payload: &'a [u8],
    },
}

/// A sequence of stack expression tokens. Unknown but framed tokens retain
/// their opcode and payload. The iterator stops after a framing error.
pub struct Expression<'a>(Reader<'a>);

impl<'a> Expression<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self(Reader::new(bytes))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.remaining.is_empty()
    }
}

impl<'a> Iterator for Expression<'a> {
    type Item = Result<Token<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.remaining.is_empty() {
            return None;
        }
        let token = read_token(&mut self.0);
        if token.is_err() {
            self.0.remaining = &[];
        }
        Some(token)
    }
}

fn read_token<'a>(reader: &mut Reader<'a>) -> Result<Token<'a>, Error> {
    let opcode = reader.u8()?;
    let size = reader.u16()?;
    let payload = reader.take(usize::from(size))?;
    let token = match (opcode, payload) {
        (b'B', &[byte]) => Token::Integer(i64::from(i8::from_le_bytes([byte]))),
        (b'W', &[a, b]) => Token::Integer(i64::from(i16::from_le_bytes([a, b]))),
        (b'I', &[a, b, c, d]) => Token::Integer(i64::from(i32::from_le_bytes([a, b, c, d]))),
        (b'L', &[a, b, c, d, e, f, g, h]) => {
            Token::Integer(i64::from_le_bytes([a, b, c, d, e, f, g, h]))
        }
        (b'F', &[a, b, c, d, e, f, g, h]) => {
            Token::Float(f64::from_le_bytes([a, b, c, d, e, f, g, h]))
        }
        (b'M', [delimiter @ (b'"' | b'\''), bytes @ .., end]) if delimiter == end => {
            Token::String {
                bytes,
                delimiter: *delimiter,
            }
        }
        (b'H' | b'V' | b'v', &[prefix, a, b]) => {
            let form = match opcode {
                b'H' => VariableForm::Scalar,
                b'V' => VariableForm::IndexBase,
                _ => VariableForm::Array,
            };
            Token::Variable {
                form,
                prefix,
                slot: u16::from_le_bytes([a, b]),
            }
        }
        (b')', [0]) => Token::Operator("index"),
        (_, []) => match operator(opcode) {
            Some(name) => Token::Operator(name),
            None => Token::Raw { opcode, payload },
        },
        _ => Token::Raw { opcode, payload },
    };
    Ok(token)
}

fn operator(opcode: u8) -> Option<&'static str> {
    Some(match opcode {
        b'!' => "!=",
        b'%' => "%",
        b'&' => "&&",
        b'*' => "*",
        b'+' => "+",
        b',' => ",",
        b'-' => "-",
        b'/' => "/",
        b'<' => "<",
        b'=' => "==",
        b'>' => ">",
        b'A' => "&",
        b'O' => "|",
        b'R' => "neg",
        b'S' => "<=",
        b'Z' => ">=",
        b'^' => "^",
        b'i' => "number",
        b's' => "string",
        b'|' => "||",
        _ => return None,
    })
}
