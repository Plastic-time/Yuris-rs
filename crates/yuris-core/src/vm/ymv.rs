use super::{Bytes, Fault, Host, Operands, Place, Program, State, Value, destination_bytes, value};

#[cfg(test)]
pub(super) mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct YmvInfo {
    pub frames: i32,
    pub width: i32,
    pub height: i32,
    pub fps: i32,
}

#[derive(Clone, Copy)]
pub struct YmvTarget<'a> {
    pub id: &'a [u8],
    /// None selects the unnumbered name; Some(0) explicitly selects ID.0.
    pub number: Option<i64>,
}

pub enum YmvOperation<'a> {
    /// Resolves an existing CG target, and returns its attached source metadata.
    /// Version 500 returns the global metadata even without a target.
    Info,
    Load(&'a [u8]),
    Frame(i32),
    End,
}

pub(super) fn execute<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<(), Fault> {
    let version = input.script.header.version;
    if !matches!(version, 481 | 500 | 555) {
        return Err(Fault::Unsupported("YMV version"));
    }
    let mut id = None;
    let mut file = None;
    let mut number = None;
    let mut frame = None;
    let mut selectors = [false; 4];
    let mut output = None;
    // The native argument decoder finishes every evaluation and guard before
    // the handler resolves a target or changes either resource or bitmap.
    for argument in input.args {
        let definition = input
            .command
            .arguments
            .get(usize::from(argument.id))
            .ok_or(Fault::Invalid("YMV argument index"))?;
        let bytes = destination_bytes(input.script, argument)?;
        if definition.name == b"LET" {
            output = Some((
                value::evaluate(state.precision, state.rules, bytes, |place| {
                    program.read(state, input.id, place)
                })?
                .place()?,
                argument.value_type,
            ));
            continue;
        }
        let value = program.evaluate(state, input.id, argument.value_type, bytes)?;
        match definition.name {
            b"ID" => id = Some(value.string()?),
            b"FILE" => file = Some(value.string()?),
            name => {
                let integer = match &value {
                    Value::Float(number)
                        if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0)
                            .contains(number) =>
                    {
                        i64::MIN
                    }
                    _ => value.int()?,
                };
                let valid = match definition.flags {
                    0 => true,
                    1 => integer >= 0,
                    3 => integer as u32 <= 1,
                    _ => return Err(Fault::Unsupported("YMV argument flag")),
                };
                if !valid {
                    return Err(Fault::Invalid("YMV operand range"));
                }
                match name {
                    b"IDNO" => number = Some(integer),
                    b"FRAME" => frame = Some(integer as i32),
                    b"NUM" => selectors[0] = true,
                    b"SX" => selectors[1] = true,
                    b"SY" => selectors[2] = true,
                    b"FPS" => selectors[3] = true,
                    _ => return Err(Fault::Unsupported("YMV operand")),
                }
            }
        }
    }
    let target = id.as_ref().map(|id: &Bytes<'_>| YmvTarget {
        id: id.get(),
        number,
    });
    let call =
        |host: &mut _, operation| Host::ymv(host, version, target, operation).map_err(Fault::Host);
    match input.command.name {
        b"YMV" => {
            if target.is_some() {
                call(host, YmvOperation::Info)?;
            }
            // Without ID, 481 and 555 read FILE and then crash attaching it
            // to the missing image; FRAME crashes reading that image. Here
            // the file is read and dropped, and FRAME does nothing, as in 500.
            if let Some(file) = &file {
                call(host, YmvOperation::Load(file.get()))?;
            }
            if let Some(frame) = frame
                && target.is_some()
            {
                call(host, YmvOperation::Frame(frame))?;
            }
            Ok(())
        }
        b"YMVEND" => {
            // 555's release helper accepts a missing image. 481 reads it
            // through a null pointer and crashes; it does nothing here too.
            if target.is_none() && version != 500 {
                return Ok(());
            }
            call(host, YmvOperation::End)?;
            Ok(())
        }
        b"YMVINFO" => {
            // 481 and 555 do not check for ID here (`0x45b38c`, `0x458fe8`).
            // IDNO alone names the image `.IDNO`. With neither, they read a
            // null name and crash; here that queries no image, which writes
            // zero, as for an image without a source.
            let target = target.or(number.map(|number| YmvTarget {
                id: b"",
                number: Some(number),
            }));
            let info = Host::ymv(host, version, target, YmvOperation::Info).map_err(Fault::Host)?;
            let result = match info {
                Some(info) => selectors
                    .iter()
                    .position(|&present| present)
                    .map(|index| [info.frames, info.width, info.height, info.fps][index]),
                None => Some(0),
            };
            if let Some(result) = result {
                write_number(program, state, input.id, output.as_ref(), i64::from(result))?;
            }
            Ok(())
        }
        _ => Err(Fault::Unsupported("YMV command")),
    }
}

pub(super) fn write_number<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    script: u32,
    output: Option<&(Place, u8)>,
    number: i64,
) -> Result<(), Fault> {
    let Some((place, kind)) = output else {
        let variable = match program.variable_mut(state, script, 0) {
            Ok(variable) => variable,
            Err(Fault::Variable(0)) => return Ok(()),
            Err(error) => return Err(error),
        };
        if variable.flat_len() == 0 {
            return Ok(());
        }
        let value = match variable.flat_value(0) {
            Value::Integer(_) => Value::Integer(number),
            Value::Float(_) => Value::Float(number as f64),
            _ => return Err(Fault::Invalid("YMV result type")),
        };
        return variable.write_flat(0, value);
    };
    // Result setters discard an out-of-bounds flat cell before checking type.
    if super::register(state.layout, place).is_none()
        && let super::Selection::Cell(indices) = &place.selection
        && let Ok(variable) = program.variable_mut(state, script, place.slot)
        && indices.len() == variable.sizes().len()
    {
        let flat =
            indices
                .iter()
                .zip(variable.sizes())
                .try_fold(0i128, |flat, (&index, &length)| {
                    flat.checked_mul(i128::from(length))?
                        .checked_add(i128::from(index))
                });
        if flat.is_some_and(|flat| flat < 0 || flat >= variable.flat_len() as i128) {
            return Ok(());
        }
    }
    let value = match kind {
        3 => return Err(Fault::Invalid("YMV result type")),
        2 => Value::Float(number as f64),
        _ => Value::Integer(number),
    };
    program.store(state, script, place, value)
}
