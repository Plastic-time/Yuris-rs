use super::native::Operands;
use super::value::Value;
use super::{Fault, Program, State};

pub(super) fn execute<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    operands: &Operands<'a, '_>,
) -> Result<(), Fault> {
    if operands.argument(b"INT").is_none() || operands.argument(b"FLT").is_none() {
        return Ok(());
    }
    let int = operands.place(program, state, b"INT")?;
    let flt = operands.place(program, state, b"FLT")?;
    let source = program.variable_mut(state, operands.id, int.slot)?;
    let mut integers = [0; 8];
    let length = source.flat_len();
    for index in [1, 2, 4, 5, 6, 7] {
        if index < length {
            let Value::Integer(value) = source.flat_value(index) else {
                return Err(Fault::Invalid("MATH3D INT storage type"));
            };
            integers[index] = *value;
        }
    }
    let target = program.variable_mut(state, operands.id, flt.slot)?;
    let length = target.flat_len();
    let mut floats = [0.0; 31];
    for (index, number) in floats.iter_mut().enumerate().take(length).skip(3) {
        let Value::Float(value) = target.flat_value(index) else {
            return Err(Fault::Invalid("MATH3D FLT storage type"));
        };
        *number = *value;
    }
    for (index, number) in (31..length).zip(project(integers, floats)) {
        target.write_flat(index, Value::Float(number))?;
    }
    Ok(())
}

// Both 481 and 555 use this projection. The input positions and the
// arithmetic order are described in docs/formats/math3d.md.
fn project(int: [i64; 8], f: [f64; 31]) -> [f64; 4] {
    let [
        _,
        group,
        reference,
        _,
        reference_mode,
        width,
        height,
        screen_space,
    ] = int;
    let (x_size, y_size) = (f[16], f[17]);
    let (pivot_x, pivot_y) = (f[18], f[19]);
    if screen_space != 0 {
        return [
            f[13] - pivot_x * x_size / 100.0,
            f[14] - pivot_y * y_size / 100.0,
            x_size,
            y_size,
        ];
    }

    let (x_scale, y_scale) = (f[20] / 100.0, f[21] / 100.0);
    let depth = f[5] + f[30];
    let depth_scale = |reference_depth: f64| ((f[27] - reference_depth + depth) / 100.0).exp2();
    let view_scale = depth_scale(f[8]);
    let mut sprite_scale = depth_scale(f[15]);
    let mut x = (f[6] - f[9] - (f[3] + f[28]) * x_scale) * view_scale
        + (width as f64 * 0.5 + f[11] * x_scale);
    let mut y = (f[7] - f[10] - (f[4] + f[29]) * y_scale) * view_scale
        + (height as f64 * 0.5 + f[12] * y_scale);

    if group != reference {
        x += f[9] * view_scale;
        y += f[10] * view_scale;
        if reference_mode == 0 {
            x += (f[13] * x_scale - pivot_x) * sprite_scale;
            y += (f[14] * y_scale - pivot_y) * sprite_scale;
        } else {
            sprite_scale = depth_scale(f[24]);
            x += ((f[13] + f[22]) * x_scale - pivot_x - f[25]) * sprite_scale;
            y += ((f[14] + f[23]) * y_scale - pivot_y - f[26]) * sprite_scale;
        }
    }
    [
        x + pivot_x * (100.0 - x_size) * sprite_scale / 100.0,
        y + pivot_y * (100.0 - y_size) * sprite_scale / 100.0,
        x_size * sprite_scale,
        y_size * sprite_scale,
    ]
}
