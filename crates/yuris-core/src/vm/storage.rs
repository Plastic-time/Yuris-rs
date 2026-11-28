use std::collections::HashMap;

use crate::ybn::{ScriptIndex, VariableInitial, VariableScope, Variables};

use super::Fault;
use super::value::{self, Bytes, Place, Selection, Value};

#[cfg(test)]
const ZERO: Value<'static> = Value::Integer(0);
const MAX_RANK: usize = 8;

pub(super) struct Declarations<'a> {
    variables: &'a Variables<'a>,
    scripts: Option<&'a ScriptIndex<'a>>,
    by_slot: HashMap<u16, Vec<usize>>,
}

impl<'a> Declarations<'a> {
    pub(super) fn new(
        variables: &'a Variables<'a>,
        scripts: Option<&'a ScriptIndex<'a>>,
    ) -> Result<Self, Fault> {
        let mut by_slot = HashMap::<u16, Vec<usize>>::new();
        by_slot
            .try_reserve(variables.variables.len())
            .map_err(Fault::Allocation)?;
        for (index, variable) in variables.variables.iter().enumerate() {
            let entries = by_slot.entry(variable.slot).or_default();
            entries.try_reserve(1).map_err(Fault::Allocation)?;
            entries.push(index);
        }
        Ok(Self {
            variables,
            scripts,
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
                    let folder = self.folder(script);
                    folder.is_some() && folder == self.folder(u32::from(variable.script_id))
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

    pub(super) fn initial(&self, index: usize) -> Result<Value<'a>, Fault> {
        match self.variables.variables[index].initial {
            VariableInitial::Integer(value) => Ok(Value::Integer(value)),
            VariableInitial::Float(value) => Ok(Value::Float(value)),
            VariableInitial::StringExpression([]) => Ok(Value::EMPTY),
            VariableInitial::StringExpression(bytes) => {
                let unavailable =
                    |_: &Place| Err(Fault::Unsupported("initializer variable reference"));
                Ok(Value::String(
                    value::evaluate(bytes, unavailable)?
                        .value(unavailable)?
                        .string()?,
                ))
            }
            VariableInitial::Unused => Err(Fault::Unsupported("untyped variable initializer")),
        }
    }

    fn folder(&self, id: u32) -> Option<&'a [u8]> {
        self.scripts?
            .scripts
            .iter()
            .find(|script| script.id == id)
            .map(|script| script.folder())
    }
}

pub(super) struct Variable<'a> {
    dims: Vec<u32>,
    default: Value<'a>,
    cells: HashMap<usize, Value<'a>>,
}

impl<'a> Variable<'a> {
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
            default,
            cells: HashMap::new(),
        })
    }

    pub(super) fn read(&self, place: &Place) -> Result<Value<'a>, Fault> {
        let index = cell(&self.dims, place)?;
        Ok(self.cells.get(&index).unwrap_or(&self.default).clone())
    }

    pub(super) fn write(&mut self, place: &Place, value: Value<'a>) -> Result<(), Fault> {
        let index = cell(&self.dims, place)?;
        let value = match self.default {
            Value::Integer(_) => Value::Integer(value.int()?),
            Value::Float(_) => Value::Float(value.float()?),
            Value::String(_) => Value::String(value.string()?),
        };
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
            for &size in indices {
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
    fn written_array_cells_stay_independent_and_are_bounds_checked() {
        let mut array = Variable::new(&[3, 2], ZERO).unwrap();
        let place = |a, b| Place {
            slot: 7,
            prefix: b'@',
            selection: Selection::Cell(vec![a, b]),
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
}
