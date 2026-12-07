use crate::ybn::{Argument, Command, Script};

use super::value::{self, Bytes, Place, Selection, Value, WriteValue};
use super::{Fault, Program, State, destination_bytes, expression_bytes, named_argument};

pub(super) struct Operands<'program, 'instruction> {
    pub(super) script: &'program Script,
    pub(super) id: u32,
    pub(super) command: &'instruction Command<'program>,
    pub(super) args: &'instruction [Argument],
}

impl<'a> Operands<'a, '_> {
    pub(super) fn argument(&self, name: &[u8]) -> Option<&Argument> {
        named_argument(self.command, self.args, name)
    }

    pub(super) fn value(
        &self,
        program: &Program<'a>,
        state: &State<'a>,
        name: &[u8],
    ) -> Result<Value<'a>, Fault> {
        let arg = self
            .argument(name)
            .ok_or(Fault::Invalid("missing command operand"))?;
        program.evaluate(
            state,
            self.id,
            arg.value_type,
            expression_bytes(self.script, arg)?,
        )
    }

    pub(super) fn int(
        &self,
        program: &Program<'a>,
        state: &State<'a>,
        name: &[u8],
        default: i64,
    ) -> Result<i64, Fault> {
        match self.argument(name) {
            Some(_) => self.value(program, state, name)?.int_at(state.rules),
            None => Ok(default),
        }
    }

    pub(super) fn place(
        &self,
        program: &Program<'a>,
        state: &State<'a>,
        name: &[u8],
    ) -> Result<Place, Fault> {
        let arg = self
            .argument(name)
            .ok_or(Fault::Invalid("missing variable operand"))?;
        value::evaluate(
            state.precision,
            state.rules,
            destination_bytes(self.script, arg)?,
            |p| program.read(state, self.id, p),
        )?
        .place()
    }

    pub(super) fn let_value(
        &self,
        program: &Program<'a>,
        state: &mut State<'a>,
        value: impl Into<WriteValue<'a>>,
    ) -> Result<(), Fault> {
        let dest = self.place(program, state, b"LET")?;
        program.store(state, self.id, &dest, value)
    }
}

pub(super) fn variables<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
) -> Result<(), Fault> {
    let present = |name: &[u8]| input.argument(name).is_some();
    let selector = input
        .args
        .iter()
        .filter_map(|arg| input.command.arguments.get(usize::from(arg.id)))
        .find(|arg| {
            matches!(
                arg.name,
                b"TYPE"
                    | b"STRTYPE"
                    | b"LENGTH"
                    | b"DIMNUM"
                    | b"SEARCH"
                    | b"STRFIRST"
                    | b"SJISCODE"
            ) || arg.name.starts_with(b"DIMSIZE")
        });
    if input.command.name == b"VARINFO" {
        let keyword = selector.ok_or(Fault::Unsupported("VARINFO query"))?.name;
        if keyword == b"STRFIRST" {
            let place = input.place(program, state, b"SET")?;
            if place.selection != Selection::Array {
                return Err(Fault::Invalid("VARINFO STRFIRST array"));
            }
            let start = input.int(program, state, b"NO", 0)?;
            let end = program
                .variable_mut(state, input.id, place.slot)?
                .sizes()
                .first()
                .copied()
                .map_or(0, i64::from);
            let end = input.int(program, state, b"NO2", end)?;
            let result = program
                .variable_mut(state, input.id, place.slot)?
                .string_first(start, end)?;
            return match result {
                Some(index) => input.let_value(program, state, Value::Integer(index)),
                None => Ok(()),
            };
        }
        let value =
            if keyword.starts_with(b"DIMSIZE") || keyword == b"DIMNUM" || keyword == b"SEARCH" {
                let place = input.place(program, state, b"SET")?;
                if place.selection != Selection::Array {
                    return Err(Fault::Invalid("VARINFO array"));
                }
                let variable = program.variable_mut(state, input.id, place.slot)?;
                match keyword {
                    b"DIMNUM" => variable.sizes().len() as i64,
                    b"SEARCH" => {
                        let query = [b"INT".as_slice(), b"FLT", b"STR"]
                            .into_iter()
                            .find(|name| present(name))
                            .ok_or(Fault::Invalid("VARINFO SEARCH value"))?;
                        let value = input.value(program, state, query)?;
                        let start = input.int(program, state, b"NO", 0)?;
                        program
                            .variable_mut(state, input.id, place.slot)?
                            .find(&value, start)?
                    }
                    dims => {
                        let axis = dims
                            .get(7)
                            .map_or(0, |digit| usize::from(digit.saturating_sub(b'1')));
                        variable
                            .sizes()
                            .get(axis)
                            .copied()
                            .map(i64::from)
                            .unwrap_or_default()
                    }
                }
            } else {
                let input_value = input.value(program, state, b"SET")?;
                match keyword {
                    b"TYPE" => match input_value {
                        Value::Integer(_) => 1,
                        Value::Float(_) => 2,
                        Value::String(_) => 3,
                    },
                    b"LENGTH" => boundaries(input_value.string()?.get()).count() as i64,
                    b"STRTYPE" => match input_value.string()?.get() {
                        [byte, _, ..] if lead(*byte) => 2,
                        [_, ..] => 1,
                        [] => 0,
                    },
                    b"SJISCODE" => {
                        let bytes = input_value.string()?;
                        match bytes.get() {
                            [a, b, ..] if lead(*a) => i64::from(u16::from_be_bytes([*a, *b])),
                            [a, ..] => i64::from(*a),
                            [] => 0,
                        }
                    }
                    _ => return Err(Fault::Unsupported("VARINFO query")),
                }
            };
        return input.let_value(program, state, Value::Integer(value));
    }

    if let Some(arg) = input.argument(b"DIMSIZE") {
        let place = input.place(program, state, b"SET")?;
        if place.selection != Selection::Array {
            return Err(Fault::Invalid("VARACT DIMSIZE array"));
        }
        let value = program
            .evaluate(
                state,
                input.id,
                arg.value_type,
                destination_bytes(input.script, arg)?,
            )?
            .int_at(state.rules)?;
        let variable = program.variable_mut(state, input.id, place.slot)?;
        let &[old] = variable.sizes() else {
            return Err(Fault::Invalid("VARACT DIMSIZE rank"));
        };
        let length = match arg.assignment {
            0 => value,
            1 => i64::from(old)
                .checked_add(value)
                .ok_or(Fault::Invalid("array length"))?,
            2 => i64::from(old)
                .checked_sub(value)
                .ok_or(Fault::Invalid("array length"))?,
            _ => return Err(Fault::Unsupported("VARACT DIMSIZE assignment")),
        };
        return variable.resize(u32::try_from(length).map_err(|_| Fault::Invalid("array length"))?);
    }
    if let Some(operation) = [b"PUSH".as_slice(), b"POP"]
        .into_iter()
        .find(|name| present(name))
    {
        let place = input.place(program, state, b"SET")?;
        let index = input.int(program, state, operation, 0)?;
        return program
            .variable_mut(state, input.id, place.slot)?
            .shift(index, operation == b"PUSH");
    }
    if present(b"INIT") {
        if present(b"SET") {
            let place = input.place(program, state, b"SET")?;
            return program
                .variable_mut(state, input.id, place.slot)?
                .reset(&place);
        }
        let runtime = state.runtime_variables.is_some();
        let selected = |declarations: &super::storage::Declarations<'_>, index: usize| {
            let variable = &declarations.rows()[index];
            if runtime
                && variable.scope == crate::ybn::VariableScope::Global
                && (!(1..=4).contains(&variable.extension)
                    || matches!(variable.initial, crate::ybn::VariableInitial::Unused))
            {
                return true;
            }
            let Some((kind, group)) = declarations.global_kind(index) else {
                return false;
            };
            input.args.iter().any(|arg| {
                input
                    .command
                    .arguments
                    .get(usize::from(arg.id))
                    .and_then(|definition| definition.name.strip_prefix(kind))
                    .is_some_and(|suffix| match suffix {
                        b"" => group == 1,
                        [b'2'] => group == 2,
                        [b'3'] => group == 3,
                        [b'4'] => runtime && group == 4,
                        _ => false,
                    })
            })
        };
        if runtime {
            for index in 0..state.declarations.rows().len() {
                if selected(&state.declarations, index) {
                    program.initialize_variable(state, index)?;
                }
            }
        } else {
            state
                .shared
                .retain(|&index, _| !selected(&state.declarations, index));
        }
        return Ok(());
    }
    let value = input.value(program, state, b"SET")?;
    let result = if present(b"TYPE") {
        match value {
            Value::String(_) if state.rules == super::value::NumericRules::Version500 => {
                value.integer_number()
            }
            Value::String(_) => value.converted_number(),
            _ => Value::String(value.string()?),
        }
    } else if present(b"COPY") || present(b"CUT") {
        let bytes = value.string()?;
        let pos = input
            .int(program, state, b"POS", 1)?
            .saturating_sub(1)
            .max(0) as usize;
        let len = input.int(program, state, b"LENGTH", i64::MAX)?.max(0) as usize;
        let text = bytes.get();
        let left = boundaries(text).nth(pos).unwrap_or(text.len());
        let right = boundaries(text)
            .nth(pos.saturating_add(len))
            .unwrap_or(text.len());
        if present(b"CUT") {
            Value::String(copy(&text[..left])?.join(&copy(&text[right..])?)?)
        } else {
            Value::String(copy(&text[left..right])?)
        }
    } else if [b"UPPER".as_slice(), b"UPPER2", b"LOWER", b"LOWER2"]
        .into_iter()
        .any(present)
    {
        let bytes = value.string()?;
        let mut out = Vec::new();
        out.try_reserve_exact(bytes.get().len())
            .map_err(Fault::Allocation)?;
        let upper = present(b"UPPER") || present(b"UPPER2");
        let text = bytes.get();
        for start in boundaries(text) {
            let byte = text[start];
            if lead(byte) && start + 1 < text.len() {
                out.extend_from_slice(&text[start..start + 2]);
            } else {
                out.push(if upper {
                    byte.to_ascii_uppercase()
                } else {
                    byte.to_ascii_lowercase()
                });
            }
        }
        Value::String(Bytes::owned(out)?)
    } else {
        return Err(Fault::Unsupported("VARACT operation"));
    };
    let rules = state.rules;
    if present(b"CUT") && !present(b"LET") {
        let place = input.place(program, state, b"SET")?;
        program
            .variable_mut(state, input.id, place.slot)?
            .write_at(rules, &place, result)
    } else {
        input.let_value(program, state, result)
    }
}

pub(super) fn math<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl super::Host,
) -> Result<(), Fault> {
    let lhs = input.value(program, state, b"SET")?;
    let has = |name: &[u8]| input.argument(name).is_some();
    if has(b"RND") {
        let lhs = lhs.int_at(state.rules)?;
        let rhs = input.int(program, state, b"SET2", 0)?;
        let (low, high) = (lhs.min(rhs), lhs.max(rhs));
        let span = high.wrapping_sub(low).wrapping_add(1);
        // The whole range wraps the span to 0, and the engine crashes in
        // `__allrem` (Four-leaf `0x424b82`). The remainder is taken as 0,
        // as for the spans 1 and -1 beside it.
        let word = i64::from(state.random.next());
        let chosen = low.wrapping_add(word.checked_rem(span).unwrap_or(0));
        return input.let_value(program, state, Value::Integer(chosen));
    }
    use crate::math::{Operand, Operation};
    let rhs = || input.value(program, state, b"SET2")?.float();
    let (op, rhs) = if has(b"POW") {
        (Operation::Pow, rhs()?)
    } else if has(b"SIN") {
        (Operation::Sin, 0.0)
    } else if has(b"COS") {
        (Operation::Cos, 0.0)
    } else if has(b"SQRT") {
        (Operation::Sqrt, 0.0)
    } else if has(b"ATAN2") {
        (Operation::Atan2, rhs()?)
    } else {
        return Err(Fault::Unsupported("MATH operation"));
    };
    let lhs = match lhs {
        Value::Integer(value)
            if op == Operation::Sqrt
                && input
                    .argument(b"SET")
                    .is_some_and(|arg| arg.value_type == 1) =>
        {
            Operand::Integer(value)
        }
        value => Operand::Float(value.float()?),
    };
    input.let_value(program, state, host.math(op, state.precision, lhs, rhs))
}

pub(super) fn copy(bytes: &[u8]) -> Result<Bytes<'static>, Fault> {
    let mut copied = Vec::new();
    copied
        .try_reserve_exact(bytes.len())
        .map_err(Fault::Allocation)?;
    copied.extend_from_slice(bytes);
    Bytes::owned(copied)
}

pub(super) fn boundaries(bytes: &[u8]) -> impl Iterator<Item = usize> {
    let mut offset = 0;
    std::iter::from_fn(move || {
        let start = offset;
        let next = *bytes.get(offset)?;
        offset += if lead(next) && offset + 1 < bytes.len() {
            2
        } else {
            1
        };
        Some(start)
    })
}

pub(super) fn lead(byte: u8) -> bool {
    matches!(byte, 0x81..=0x9f | 0xe0..=0xfc)
}
