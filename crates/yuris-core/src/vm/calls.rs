use crate::ybn::RegisterLayout;

use super::Fault;
use super::value::{Place, Selection, Value, WriteValue};

/// The registers that hold a value: their lane, their index from zero, and
/// the value. Most calls fill one or two of the 48.
#[derive(Default)]
pub(super) struct Parameters<'a>(Vec<(usize, usize, Value<'a>)>);

/// The most registers of one type in any build.
const LANE: usize = 16;

impl<'a> Parameters<'a> {
    fn find(&self, lane: usize, index: usize) -> Option<&Value<'a>> {
        self.0
            .iter()
            .find(|entry| (entry.0, entry.1) == (lane, index))
            .map(|entry| &entry.2)
    }

    fn write(&mut self, lane: usize, index: usize, value: Value<'a>) -> Result<(), Fault> {
        let mut entries = self.0.iter_mut();
        if let Some(entry) = entries.find(|entry| (entry.0, entry.1) == (lane, index)) {
            entry.2 = value;
        } else {
            self.0.try_reserve(1).map_err(Fault::Allocation)?;
            self.0.push((lane, index, value));
        }
        Ok(())
    }

    pub(super) fn put(
        &mut self,
        name: &[u8],
        prefix: &[u8],
        layout: RegisterLayout,
        rules: crate::vm::value::NumericRules,
        value: Value<'a>,
    ) -> Result<(), Fault> {
        let tail = name
            .strip_prefix(prefix)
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
        let (lane, value) = match kind {
            b"INT" => (0, Value::Integer(value.int_at(rules)?)),
            b"FLT" => (1, Value::Float(value.float()?)),
            b"STR" => (2, Value::String(value.string()?)),
            _ => return Err(Fault::Invalid("call register type")),
        };
        let index = index
            .checked_sub(1)
            .filter(|&index| index < layout.slots.min(LANE))
            .ok_or(Fault::Invalid("call register index"))?;
        if self.find(lane, index).is_some() {
            return Err(Fault::Invalid("duplicate call register"));
        }
        self.write(lane, index, value)
    }

    /// Stores a script write to a typed register cell, converting the value
    /// to the lane's type like the declaration does. The presence lane is
    /// derived from the other lanes and cannot be written.
    pub(super) fn set(
        &mut self,
        field: u16,
        place: &Place,
        count: usize,
        rules: crate::vm::value::NumericRules,
        value: impl Into<WriteValue<'a>>,
    ) -> Result<(), Fault> {
        let value = value.into();
        let index = cell(place, count)?;
        let (lane, value) = match field {
            0 => (0, Value::Integer(value.int_at(rules)?)),
            1 => (1, Value::Float(value.float()?)),
            2 => (2, Value::String(value.string()?)),
            _ => return Err(Fault::Unsupported("write to a call register presence flag")),
        };
        let index = index
            .checked_sub(1)
            .filter(|&index| index < LANE)
            .ok_or(Fault::Unsupported("write to call register cell 0"))?;
        self.write(lane, index, value)
    }

    pub(super) fn get(&self, field: u16, place: &Place, count: usize) -> Result<Value<'a>, Fault> {
        let index = cell(place, count)?;
        let read = |lane| self.find(lane, index.checked_sub(1)?).cloned();
        Ok(match field {
            0 => read(0).unwrap_or(Value::Integer(0)),
            1 => read(1).unwrap_or(Value::Float(0.0)),
            2 => read(2).unwrap_or(Value::EMPTY),
            3 => Value::Integer(i64::from((0..3).any(|lane| read(lane).is_some()))),
            _ => return Err(Fault::Invalid("call register field")),
        })
    }
}

/// The one-based cell a register reference selects, bounded by the
/// layout's register count.
fn cell(place: &Place, count: usize) -> Result<usize, Fault> {
    let Selection::Cell(indices) = &place.selection else {
        return Err(Fault::Invalid("call register reference"));
    };
    let &[index] = indices.as_slice() else {
        return Err(Fault::Invalid("call register rank"));
    };
    usize::try_from(index)
        .ok()
        .filter(|&i| i <= count)
        .ok_or(Fault::Index {
            slot: place.slot,
            index,
            length: count as u32 + 1,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_500_integer_register_arguments_and_writes_use_fistp() {
        use crate::vm::value::NumericRules;
        let layout = registers(500).unwrap();
        let place = Place {
            slot: layout.parameters,
            prefix: b'@',
            selection: Selection::Cell([1].into()),
        };
        for (rules, expected) in [
            (NumericRules::Version500, i64::MIN),
            (NumericRules::Legacy, i64::MAX),
        ] {
            let mut arguments = Parameters::default();
            arguments
                .put(b"PINT", b"P", layout, rules, Value::Float(2f64.powi(63)))
                .unwrap();
            assert_eq!(
                arguments.get(0, &place, layout.slots).unwrap(),
                Value::Integer(expected)
            );
            arguments
                .set(0, &place, layout.slots, rules, Value::Float(f64::INFINITY))
                .unwrap();
            assert_eq!(
                arguments.get(0, &place, layout.slots).unwrap(),
                Value::Integer(expected)
            );
        }
    }
    use crate::ybn::registers;

    #[test]
    fn reads_typed_one_based_registers_and_presence_flags() {
        let layout = registers(481).unwrap();
        let mut arguments = Parameters::default();
        arguments
            .put(
                b"PINT2",
                b"P",
                layout,
                crate::vm::value::NumericRules::Legacy,
                Value::Integer(44),
            )
            .unwrap();
        arguments
            .put(
                b"PSTR2",
                b"P",
                layout,
                crate::vm::value::NumericRules::Legacy,
                Value::String(super::super::value::Bytes::Borrowed(b"test")),
            )
            .unwrap();
        let place = |i| Place {
            slot: 53,
            prefix: b'@',
            selection: Selection::Cell([i].into()),
        };
        assert_eq!(arguments.get(0, &place(2), 16).unwrap(), Value::Integer(44));
        assert_eq!(arguments.get(1, &place(2), 16).unwrap(), Value::Float(0.0));
        assert_eq!(
            arguments
                .get(2, &place(2), 16)
                .unwrap()
                .string()
                .unwrap()
                .get(),
            b"test"
        );
        assert_eq!(arguments.get(3, &place(2), 16).unwrap(), Value::Integer(1));
        assert_eq!(arguments.get(3, &place(1), 16).unwrap(), Value::Integer(0));
    }
}
