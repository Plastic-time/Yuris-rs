use super::native::Operands;
use super::value::Value;
use super::{Fault, Host, Program, State};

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
    let number = input.int(program, state, b"NO", 0)?;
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
            let Some(field) = [b"EXIST".as_slice(), b"X", b"Y", b"SX", b"SY", b"E"]
                .into_iter()
                .find(|name| query(name))
            else {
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
