use crate::ybn::RegisterLayout;

use super::Fault;
use super::value::{Place, Selection, Value};

#[derive(Default)]
pub(super) struct Parameters<'a>([Option<Value<'a>>; 16]);

impl<'a> Parameters<'a> {
    pub(super) fn put(
        &mut self,
        name: &[u8],
        result: bool,
        layout: RegisterLayout,
        value: Value<'a>,
    ) -> Result<(), Fault> {
        let tail = name
            .strip_prefix(if result { b"R" } else { b"P" })
            .ok_or(Fault::Invalid("call register name"))?;
        let (kind, digits) = tail
            .split_at_checked(3)
            .ok_or(Fault::Invalid("call register type"))?;
        let index = if digits.is_empty() {
            1
        } else {
            std::str::from_utf8(digits)
                .ok()
                .and_then(|t| t.parse::<usize>().ok())
                .ok_or(Fault::Invalid("call register index"))?
        };
        let destination = index
            .checked_sub(1)
            .filter(|&index| index < layout.slots)
            .and_then(|index| self.0.get_mut(index))
            .ok_or(Fault::Invalid("call register index"))?;
        if destination.is_some() {
            return Err(Fault::Invalid("duplicate call register"));
        }
        *destination = Some(match kind {
            b"INT" => Value::Integer(value.int()?),
            b"FLT" => Value::Float(value.float()?),
            b"STR" => Value::String(value.string()?),
            _ => return Err(Fault::Invalid("call register type")),
        });
        Ok(())
    }

    pub(super) fn get(&self, field: u16, place: &Place, count: usize) -> Result<Value<'a>, Fault> {
        let Selection::Cell(indices) = &place.selection else {
            return Err(Fault::Invalid("call register reference"));
        };
        let &[index] = indices.as_slice() else {
            return Err(Fault::Invalid("call register rank"));
        };
        let index = usize::try_from(index)
            .ok()
            .filter(|&i| i <= count)
            .ok_or(Fault::Index {
                slot: place.slot,
                index,
                length: count as u32 + 1,
            })?;
        let value = index
            .checked_sub(1)
            .and_then(|i| self.0.get(i))
            .and_then(Option::as_ref);
        Ok(match (field, value) {
            (0, Some(v @ Value::Integer(_)))
            | (1, Some(v @ Value::Float(_)))
            | (2, Some(v @ Value::String(_))) => v.clone(),
            (0, _) => Value::Integer(0),
            (1, _) => Value::Float(0.0),
            (2, _) => Value::EMPTY,
            (3, _) => Value::Integer(i64::from(value.is_some())),
            _ => return Err(Fault::Invalid("call register field")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ybn::registers;

    #[test]
    fn reads_typed_one_based_registers_and_presence_flags() {
        let layout = registers(481).unwrap();
        let mut arguments = Parameters::default();
        arguments
            .put(b"PINT2", false, layout, Value::Integer(44))
            .unwrap();
        let place = |i| Place {
            slot: 53,
            prefix: b'@',
            selection: Selection::Cell(vec![i]),
        };
        assert_eq!(arguments.get(0, &place(2), 16).unwrap(), Value::Integer(44));
        assert_eq!(arguments.get(1, &place(2), 16).unwrap(), Value::Float(0.0));
        assert_eq!(arguments.get(3, &place(2), 16).unwrap(), Value::Integer(1));
        assert_eq!(arguments.get(3, &place(1), 16).unwrap(), Value::Integer(0));
    }
}
