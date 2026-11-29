use super::native::Operands;
use super::value::{Bytes, Value};
use super::{Fault, Host, Program, State, VisualResult, destination_bytes};

/// The part of a graphical layer that headless scripts can query.
#[derive(Default)]
pub struct LayerChange {
    pub create: bool,
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub enabled: Option<i64>,
}

pub enum LayerOperation<'a> {
    Change(LayerChange),
    Remove,
    Query(&'a [u8]),
}

/// Evaluated operands for a native graphics or text-setting command.
pub struct VisualCommand<'a> {
    pub name: &'a [u8],
    pub operands: Vec<VisualOperand<'a>>,
}

pub struct VisualOperand<'a> {
    pub name: &'a [u8],
    pub assignment: u8,
    value: Option<Value<'a>>,
}

impl<'a> VisualOperand<'a> {
    pub fn new(name: &'a [u8], value: VisualResult) -> Self {
        Self {
            name,
            assignment: 0,
            value: match value {
                VisualResult::Unchanged => None,
                VisualResult::Integer(value) => Some(Value::Integer(value)),
                VisualResult::Text(bytes) => Some(Value::String(Bytes::Owned(bytes.into()))),
                VisualResult::DialogInput { .. } => None,
            },
        }
    }

    pub fn integer(&self) -> Option<i64> {
        self.value.as_ref()?.int().ok()
    }

    pub fn text(&self) -> Option<&[u8]> {
        match self.value.as_ref()? {
            Value::String(bytes) => Some(bytes.get()),
            _ => None,
        }
    }
}

impl<'a> VisualCommand<'a> {
    pub fn operand(&self, name: &[u8]) -> Option<&VisualOperand<'a>> {
        self.operands.iter().find(|operand| operand.name == name)
    }
}

pub(super) fn visual<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
) -> Result<VisualCommand<'a>, Fault> {
    let mut operands = Vec::new();
    operands
        .try_reserve_exact(input.args.len())
        .map_err(Fault::Allocation)?;
    for arg in input.args {
        let name = input
            .command
            .arguments
            .get(usize::from(arg.id))
            .map_or(b"".as_slice(), |definition| definition.name);
        // LET is written by the VM. An operand with no expression can still
        // be reported by the renderer, together with its keyword and site.
        let value = if matches!(name, b"LET" | b"LETSTR") {
            None
        } else if let Ok(bytes) = destination_bytes(input.script, arg) {
            Some(program.evaluate(state, input.id, bytes)?)
        } else {
            None
        };
        operands.push(VisualOperand {
            name,
            assignment: arg.assignment,
            value,
        });
    }
    Ok(VisualCommand {
        name: input.command.name,
        operands,
    })
}

pub(super) fn graphics<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<bool, Fault> {
    if input.argument(b"ID").is_none() {
        return Ok(false);
    }
    let id = input.value(program, state, b"ID")?.string()?;
    let number = if host.draws() && input.argument(b"IDNO").is_some() {
        input.int(program, state, b"IDNO", 0)?
    } else {
        input.int(program, state, b"NO", 0)?
    };
    let query = |name: &[u8]| input.argument(name).is_some();
    let operand = |name: &[u8]| -> Result<Option<i64>, Fault> {
        if input.argument(name).is_some_and(|arg| arg.assignment == 0) {
            return Ok(Some(input.int(program, state, name, 0)?));
        }
        Ok(None)
    };
    let update = match input.command.name {
        b"CG" => LayerOperation::Change(LayerChange {
            create: query(b"FILE") || query(b"SX") || query(b"SY"),
            x: operand(b"X")?,
            y: operand(b"Y")?,
            width: operand(b"SX")?,
            height: operand(b"SY")?,
            enabled: operand(b"E")?,
        }),
        b"CGACT" => LayerOperation::Change(LayerChange {
            create: [
                b"SIZE".as_slice(),
                b"SIZE2",
                b"SIZE4",
                b"COPY",
                b"COPY2",
                b"TEXT",
            ]
            .into_iter()
            .any(query),
            width: operand(b"SX")?,
            height: operand(b"SY")?,
            ..LayerChange::default()
        }),
        b"CGEND" => LayerOperation::Remove,
        b"CGINFO" => {
            let base = [b"EXIST".as_slice(), b"X", b"Y", b"SX", b"SY", b"E"];
            let Some(field) = base.into_iter().find(|name| query(name)).or_else(|| {
                if !host.draws() {
                    return None;
                }
                [b"A".as_slice(), b"Z", b"LINT", b"LINT2"]
                    .into_iter()
                    .find(|name| query(name))
            }) else {
                return Ok(false);
            };
            LayerOperation::Query(field)
        }
        _ => return Ok(false),
    };
    let result = host.layer(id.get(), number, update).map_err(Fault::Host)?;
    if input.command.name == b"CGINFO" {
        let Some(result) = result else {
            return Ok(false);
        };
        input.let_value(program, state, Value::Integer(result))?;
    }
    Ok(true)
}
