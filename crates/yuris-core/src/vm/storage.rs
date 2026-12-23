use std::collections::HashMap;

use crate::ybn::{ScriptIndex, ScriptIndexEntry, VariableInitial, VariableScope, Variables};

use super::Fault;
use super::slots::{SlotMap, SlotSet};
use super::value::{self, Bytes, Place, Selection, Value};

#[cfg(test)]
const ZERO: Value<'static> = Value::Integer(0);
const MAX_RANK: usize = 8;

#[derive(Default)]
pub(super) struct RuntimeVariables<'a> {
    pub slots: SlotMap<u16, RuntimeVariable<'a>>,
    pub cached_scripts: SlotSet<u32>,
}

pub(super) struct RuntimeVariable<'a> {
    pub definition: Option<usize>,
    pub data: Option<Variable<'a>>,
}

pub(super) struct Declarations<'a> {
    variables: &'a Variables<'a>,
    folders: HashMap<u32, &'a [u8]>,
    by_slot: SlotMap<u16, Vec<usize>>,
}

impl<'a> Declarations<'a> {
    pub(super) fn rows(&self) -> &'a [crate::ybn::Variable<'a>] {
        &self.variables.variables
    }

    pub(super) fn new(
        variables: &'a Variables<'a>,
        scripts: Option<&'a ScriptIndex<'a>>,
    ) -> Result<Self, Fault> {
        let mut by_slot = SlotMap::<u16, Vec<usize>>::default();
        by_slot
            .try_reserve(variables.variables.len())
            .map_err(Fault::Allocation)?;
        for (index, variable) in variables.variables.iter().enumerate() {
            let entries = by_slot.entry(variable.slot).or_default();
            entries.try_reserve(1).map_err(Fault::Allocation)?;
            entries.push(index);
        }
        let mut folders = HashMap::new();
        if let Some(index) = scripts {
            folders
                .try_reserve(index.scripts.len())
                .map_err(Fault::Allocation)?;
            folders.extend(
                index
                    .scripts
                    .iter()
                    .map(|script| (script.id, script.folder())),
            );
        }
        Ok(Self {
            variables,
            folders,
            by_slot,
        })
    }

    pub(super) fn find(&self, script: u32, slot: u16) -> Result<Option<usize>, Fault> {
        let Some(entries) = self.by_slot.get(&slot) else {
            return Ok(None);
        };
        let mut matches = entries.iter().copied().filter(|&index| {
            let variable = &self.variables.variables[index];
            match variable.scope {
                VariableScope::Global => true,
                VariableScope::Static => u32::from(variable.script_id) == script,
                VariableScope::Folder => {
                    if script == u32::from(variable.script_id) {
                        return true;
                    }
                    self.folders
                        .get(&script)
                        .zip(self.folders.get(&u32::from(variable.script_id)))
                        .is_some_and(|(&folder, &owner)| {
                            ScriptIndexEntry::folders(folder).any(|candidate| candidate == owner)
                        })
                }
            }
        });
        match (matches.next(), matches.next()) {
            (one, None) => Ok(one),
            _ => Err(Fault::Variable(slot)),
        }
    }

    pub(super) fn dimensions(&self, index: usize) -> &[u32] {
        &self.variables.variables[index].dimensions
    }

    pub(super) fn is_at_slot(&self, index: usize, slot: u16) -> bool {
        self.variables
            .variables
            .get(index)
            .is_some_and(|var| var.slot == slot)
    }

    pub(super) fn global_kind(&self, index: usize) -> Option<(&'static [u8], u8)> {
        let variable = &self.variables.variables[index];
        if variable.scope != VariableScope::Global {
            return None;
        }
        let kind = match variable.initial {
            VariableInitial::Integer(_) => b"G_INT".as_slice(),
            VariableInitial::Float(_) => b"G_FLT",
            VariableInitial::StringExpression(_) => b"G_STR",
            VariableInitial::Unused => return None,
        };
        Some((kind, variable.extension))
    }

    pub(super) fn initial(
        &self,
        index: usize,
        precision: crate::x87::Precision,
        rules: crate::vm::value::NumericRules,
        read: impl Fn(u32, &Place) -> Result<Value<'a>, Fault>,
    ) -> Result<Value<'a>, Fault> {
        let variable = &self.variables.variables[index];
        match variable.initial {
            VariableInitial::Integer(value) => Ok(Value::Integer(value)),
            VariableInitial::Float(value) => Ok(Value::Float(value)),
            VariableInitial::StringExpression([]) => Ok(Value::EMPTY),
            VariableInitial::StringExpression(bytes) => {
                let read = |place: &Place| read(u32::from(variable.script_id), place);
                Ok(Value::String(
                    value::evaluate(precision, rules, bytes, read)?
                        .pushed(rules, value::Lane::Integer, read)?
                        .string()?,
                ))
            }
            VariableInitial::Unused => Err(Fault::Unsupported("untyped variable initializer")),
        }
    }
}

pub(super) struct Variable<'a> {
    dims: Vec<u32>,
    initial: Value<'a>,
    default: Value<'a>,
    cells: SlotMap<usize, Value<'a>>,
}

impl<'a> Variable<'a> {
    pub(super) fn sizes(&self) -> &[u32] {
        &self.dims
    }

    /// Whether the declaration made this a float variable (type 2).
    pub(super) fn holds_floats(&self) -> bool {
        matches!(self.initial, Value::Float(_))
    }

    pub(super) fn holds_integers(&self) -> bool {
        matches!(self.initial, Value::Integer(_))
    }

    pub(super) fn holds_strings(&self) -> bool {
        matches!(self.initial, Value::String(_))
    }

    pub(super) fn load_config_integers(&mut self, values: &[i64]) -> Result<(), Fault> {
        if self.dims != [256, 256]
            || values.len() != 256 * 256
            || !matches!(self.initial, Value::Integer(_))
        {
            return Err(Fault::Invalid("config target integer matrix shape"));
        }
        let Value::Integer(default) = self.default else {
            return Err(Fault::Invalid("config target integer matrix type"));
        };
        let mut cells = SlotMap::default();
        cells
            .try_reserve(values.iter().filter(|&&value| value != default).count())
            .map_err(Fault::Allocation)?;
        for (index, &value) in values.iter().enumerate() {
            if value != default {
                cells.insert(index, Value::Integer(value));
            }
        }
        self.cells = cells;
        Ok(())
    }

    pub(super) fn resize(&mut self, length: u32) -> Result<(), Fault> {
        let [dim] = self.dims.as_mut_slice() else {
            return Err(Fault::Invalid("array resize rank"));
        };
        let length = length as usize;
        self.cells.retain(|&index, _| index < length);
        *dim = length as u32;
        Ok(())
    }

    pub(super) fn reset(&mut self, place: &Place) -> Result<(), Fault> {
        if place.selection == Selection::Array {
            self.default = self.initial.clone();
            self.cells.clear();
        } else {
            self.write(place, self.initial.clone())?;
        }
        Ok(())
    }

    pub(super) fn shift(&mut self, index: i64, insert: bool) -> Result<(), Fault> {
        let &[length] = self.dims.as_slice() else {
            return Err(Fault::Invalid("array shift rank"));
        };
        let start = usize::try_from(index)
            .ok()
            .filter(|&index| index < length as usize)
            .ok_or(Fault::Invalid("array shift position"))?;
        let mut shifted = SlotMap::default();
        shifted
            .try_reserve(self.cells.len())
            .map_err(Fault::Allocation)?;
        for (index, value) in self.cells.drain() {
            if index < start {
                shifted.insert(index, value);
            } else if insert && index + 1 < length as usize {
                shifted.insert(index + 1, value);
            } else if !insert && index > start {
                shifted.insert(index - 1, value);
            }
        }
        self.cells = shifted;
        Ok(())
    }

    pub(super) fn find(&self, value: &Value<'_>, start: i64) -> Result<i64, Fault> {
        let &[dim] = self.dims.as_slice() else {
            return Err(Fault::Invalid("array search rank"));
        };
        let low = start.max(0) as usize;
        let highest = dim as usize;
        // Only a written cell can differ from the initial value.
        let equal = |other: &Value<'_>| match (value, other) {
            (Value::String(left), Value::String(right)) => left.get() == right.get(),
            (left, right) => left == right,
        };
        let present = self
            .cells
            .iter()
            .filter(|(i, v)| **i >= low && equal(v))
            .map(|(&i, _)| i)
            .min();
        let first_empty = if equal(&self.default) {
            (low..highest).find(|i| !self.cells.contains_key(i))
        } else {
            None
        };
        Ok(present
            .into_iter()
            .chain(first_empty)
            .min()
            .map_or(-1, |i| i as i64))
    }

    pub(super) fn string_first(&self, start: i64, end: i64) -> Result<Option<i64>, Fault> {
        if !matches!(self.default, Value::String(_)) {
            return Ok(None);
        }
        if start > end {
            return Ok(Some(start));
        }
        let len = self.flat_len();
        let bound = |index| {
            usize::try_from(index)
                .ok()
                .filter(|&index| index < len)
                .ok_or(Fault::Invalid("VARINFO STRFIRST index"))
        };
        let (low, high) = (bound(start)?, bound(end)?);
        let default = (low..=high)
            .find(|index| !self.cells.contains_key(index))
            .map(|index| (index, &self.default));
        let mut best = None;
        for (index, value) in self
            .cells
            .iter()
            .filter(|(index, _)| (low..=high).contains(*index))
            .map(|(&index, value)| (index, value))
            .chain(default)
        {
            let Value::String(value) = value else {
                return Err(Fault::Invalid("VARINFO STRFIRST string storage"));
            };
            let text = value
                .get()
                .split(|&byte| byte == 0)
                .next()
                .unwrap_or_default();
            if best.is_none_or(|(old_index, old_text)| (text, index) < (old_text, old_index)) {
                best = Some((index, text));
            }
        }
        Ok(best.map(|(index, _)| index as i64))
    }

    pub(super) fn new(dims: &[u32], default: Value<'a>) -> Result<Self, Fault> {
        if dims.len() > MAX_RANK {
            return Err(Fault::Invalid("array has more than eight dimensions"));
        }
        dims.iter()
            .try_fold(1usize, |size, &dim| size.checked_mul(dim as usize))
            .ok_or(Fault::Invalid("array dimensions overflow"))?;
        let mut sizes = Vec::new();
        sizes
            .try_reserve_exact(dims.len())
            .map_err(Fault::Allocation)?;
        sizes.extend_from_slice(dims);
        Ok(Self {
            dims: sizes,
            initial: default.clone(),
            default,
            cells: SlotMap::default(),
        })
    }

    pub(super) fn read(&self, place: &Place) -> Result<Value<'a>, Fault> {
        let index = cell(&self.dims, place)?;
        Ok(self.flat_value(index).clone())
    }

    pub(super) fn flat_len(&self) -> usize {
        self.dims.iter().map(|&dim| dim as usize).product()
    }

    pub(super) fn flat_value(&self, index: usize) -> &Value<'a> {
        self.cells.get(&index).unwrap_or(&self.default)
    }

    pub(super) fn write_at(
        &mut self,
        rules: crate::vm::value::NumericRules,
        place: &Place,
        value: impl Into<super::value::WriteValue<'a>>,
    ) -> Result<(), Fault> {
        use super::value::WriteValue;
        let value = match value.into() {
            WriteValue::Value(value) if matches!(self.default, Value::Integer(_)) => {
                Value::Integer(value.converted_number().int_at(rules)?)
            }
            WriteValue::Value(value) => value,
            value @ WriteValue::Math(_) => match self.default {
                Value::Integer(_) => Value::Integer(value.int_at(rules)?),
                Value::Float(_) => Value::Float(value.float()?),
                Value::String(_) => Value::String(value.string()?),
            },
        };
        self.write(place, value)
    }

    pub(super) fn write(&mut self, place: &Place, value: Value<'a>) -> Result<(), Fault> {
        let value = match self.default {
            Value::Integer(_) => Value::Integer(value.converted_number().int()?),
            Value::Float(_) => Value::Float(value.converted_number().float()?),
            Value::String(_) => Value::String(value.string()?),
        };
        if place.selection == Selection::Array && !self.dims.is_empty() {
            self.default = value;
            self.cells.clear();
            return Ok(());
        }
        let index = cell(&self.dims, place)?;
        self.write_flat(index, value)
    }

    pub(super) fn reserve_cells(&mut self, count: usize) -> Result<(), Fault> {
        self.cells.try_reserve(count).map_err(Fault::Allocation)
    }

    pub(super) fn write_flat(&mut self, index: usize, value: Value<'a>) -> Result<(), Fault> {
        let is_default = match (&value, &self.default) {
            (Value::Float(value), Value::Float(default)) => value.to_bits() == default.to_bits(),
            _ => value == self.default,
        };
        if is_default {
            self.cells.remove(&index);
            return Ok(());
        }
        self.cells.try_reserve(1).map_err(Fault::Allocation)?;
        self.cells.insert(index, value);
        Ok(())
    }
}

pub(super) fn cell(dims: &[u32], place: &Place) -> Result<usize, Fault> {
    match &place.selection {
        Selection::Scalar if dims.is_empty() => Ok(0),
        Selection::Cell(indices) if !indices.is_empty() && indices.len() == dims.len() => {
            let mut flat = 0usize;
            for (&index, &dim) in indices.iter().zip(dims) {
                let index = u32::try_from(index)
                    .ok()
                    .filter(|&index| index < dim)
                    .ok_or(Fault::Index {
                        slot: place.slot,
                        index,
                        length: dim,
                    })?;
                flat = flat
                    .checked_mul(dim as usize)
                    .and_then(|flat| flat.checked_add(index as usize))
                    .ok_or(Fault::Invalid("array index overflows"))?;
            }
            Ok(flat)
        }
        _ => Err(Fault::Invalid("array rank or scalar reference")),
    }
}

pub(super) fn dimensions(place: &Place) -> Result<Vec<u32>, Fault> {
    match &place.selection {
        Selection::Scalar => Ok(Vec::new()),
        Selection::Cell(indices) if indices.len() <= MAX_RANK && !indices.is_empty() => {
            let mut dims = Vec::new();
            dims.try_reserve_exact(indices.len())
                .map_err(Fault::Allocation)?;
            for &size in indices.iter() {
                dims.push(u32::try_from(size).map_err(|_| Fault::Invalid("array dimension"))?);
            }
            Ok(dims)
        }
        _ => Err(Fault::Invalid("array declaration")),
    }
}

const CHARACTERS: [[u8; 1]; 256] = {
    let mut table = [[0]; 256];
    let mut i = 0;
    while i < table.len() {
        table[i] = [i as u8];
        i += 1;
    }
    table
};

pub(super) fn character(place: &Place) -> Result<Value<'static>, Fault> {
    let index = cell(&[256], place)?;
    let bytes = CHARACTERS
        .get(index)
        .ok_or(Fault::Invalid("character index"))?;
    Ok(Value::String(Bytes::Borrowed(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_minimum_uses_sparse_defaults_nul_termination_and_unsigned_bytes() {
        let mut array = Variable::new(&[7], Value::String(Bytes::Borrowed(b"z"))).unwrap();
        let place = |index| Place {
            slot: 7,
            prefix: b'$',
            selection: Selection::Cell([index].into()),
        };
        for (index, text) in [
            (1, b"b\0suffix".as_slice()),
            (3, b"b"),
            (5, b"\x80"),
            (6, b"a"),
        ] {
            array
                .write(&place(index), Value::String(Bytes::Borrowed(text)))
                .unwrap();
        }
        assert_eq!(array.string_first(0, 5).unwrap(), Some(1));
        assert_eq!(array.string_first(2, 5).unwrap(), Some(3));
        assert_eq!(array.string_first(4, 6).unwrap(), Some(6));
        assert_eq!(array.string_first(0, 0).unwrap(), Some(0));
        assert_eq!(array.string_first(8, -3).unwrap(), Some(8));
        assert!(array.string_first(-1, 4).is_err());
        assert!(array.string_first(0, 7).is_err());
        assert_eq!(
            Variable::new(&[7], ZERO)
                .unwrap()
                .string_first(0, 6)
                .unwrap(),
            None
        );
    }

    #[test]
    fn written_array_cells_stay_independent_and_are_bounds_checked() {
        let mut array = Variable::new(&[3, 2], ZERO).unwrap();
        let place = |a, b| Place {
            slot: 7,
            prefix: b'@',
            selection: Selection::Cell([a, b].into()),
        };
        array.write(&place(1, 0), Value::Integer(20)).unwrap();
        array.write(&place(0, 1), Value::Integer(13)).unwrap();
        assert_eq!(array.read(&place(1, 0)).unwrap(), Value::Integer(20));
        assert_eq!(array.read(&place(0, 1)).unwrap(), Value::Integer(13));
        assert_eq!(array.read(&place(1, 1)).unwrap(), ZERO);
        assert!(matches!(
            array.read(&place(1, 2)),
            Err(Fault::Index {
                slot: 7,
                index: 2,
                length: 2
            })
        ));
    }

    #[test]
    fn config_replacement_preserves_initial_values_and_rejects_other_shapes_atomically() {
        let cell = Place {
            slot: 1173,
            prefix: b'@',
            selection: Selection::Cell([1, 2].into()),
        };
        let all = Place {
            selection: Selection::Array,
            ..cell.clone()
        };
        let mut array = Variable::new(&[256, 256], Value::Integer(7)).unwrap();
        array.write(&cell, Value::Integer(19)).unwrap();
        assert!(array.load_config_integers(&[0; 3]).is_err());
        assert_eq!(array.read(&cell).unwrap(), Value::Integer(19));
        let mut values = vec![0; 256 * 256];
        values[258] = -17;
        array.load_config_integers(&values).unwrap();
        assert_eq!(array.read(&cell).unwrap(), Value::Integer(-17));
        array.reset(&all).unwrap();
        assert_eq!(array.read(&cell).unwrap(), Value::Integer(7));
        let mut wrong = Variable::new(&[256, 255], Value::Integer(7)).unwrap();
        wrong.write(&cell, Value::Integer(19)).unwrap();
        assert!(wrong.load_config_integers(&values).is_err());
        assert_eq!(wrong.read(&cell).unwrap(), Value::Integer(19));
        let mut float = Variable::new(&[256, 256], Value::Float(7.0)).unwrap();
        float.write(&cell, Value::Float(19.0)).unwrap();
        assert!(float.load_config_integers(&values).is_err());
        assert_eq!(float.read(&cell).unwrap(), Value::Float(19.0));
    }

    #[test]
    fn whole_array_assignment_replaces_cells_and_init_restores_declaration() {
        let mut array = Variable::new(&[3], Value::Integer(4)).unwrap();
        let cell = Place {
            slot: 1,
            prefix: b'@',
            selection: Selection::Cell([1].into()),
        };
        let all = Place {
            selection: Selection::Array,
            ..cell.clone()
        };
        array.write(&cell, Value::Integer(8)).unwrap();
        array.write(&all, Value::Integer(7)).unwrap();
        assert_eq!(array.read(&cell).unwrap(), Value::Integer(7));
        array.write(&cell, Value::EMPTY).unwrap();
        assert_eq!(array.read(&cell).unwrap(), Value::Integer(0));
        array.reset(&all).unwrap();
        assert_eq!(array.read(&cell).unwrap(), Value::Integer(4));
    }
}
