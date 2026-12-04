use std::io;

use super::{
    Program, Site, State,
    value::{Place, Selection, Value},
};

/// Logical position before a WAIT instruction has taken effect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WaitCheckpoint {
    pub site: Site,
    pub index: u32,
    pub game_ms: i64,
}

/// Read-only variable access during a checkpoint callback. `script` selects
/// the declaration scope; an empty index list requests a scalar.
pub trait VariableView {
    fn integer(&self, script: u32, slot: u16, indices: &[i64]) -> io::Result<i64>;
    fn bytes(
        &self,
        script: u32,
        slot: u16,
        indices: &[i64],
        max_bytes: usize,
    ) -> io::Result<Vec<u8>>;
}

pub(super) struct Reader<'view, 'a> {
    pub program: &'view Program<'a>,
    pub state: &'view State<'a>,
}

impl VariableView for Reader<'_, '_> {
    fn integer(&self, script: u32, slot: u16, indices: &[i64]) -> io::Result<i64> {
        let value = self
            .program
            .read_observed(
                self.state,
                script,
                &Place {
                    slot,
                    prefix: b'@',
                    selection: selection(indices)?,
                },
            )
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{error:?}")))?;
        match value {
            Value::Integer(value) => Ok(value),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "observed variable is not an integer",
            )),
        }
    }

    fn bytes(
        &self,
        script: u32,
        slot: u16,
        indices: &[i64],
        max_bytes: usize,
    ) -> io::Result<Vec<u8>> {
        let value = self
            .program
            .read_observed(
                self.state,
                script,
                &Place {
                    slot,
                    prefix: b'$',
                    selection: selection(indices)?,
                },
            )
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{error:?}")))?;
        let Value::String(value) = value else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "observed variable is not a byte string",
            ));
        };
        let bytes = value.get();
        if bytes.len() > max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "observed string exceeds the caller limit",
            ));
        }
        let mut result = Vec::new();
        result
            .try_reserve_exact(bytes.len())
            .map_err(io::Error::other)?;
        result.extend_from_slice(bytes);
        Ok(result)
    }
}

fn selection(indices: &[i64]) -> io::Result<Selection> {
    if indices.len() > 8 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "observed variable rank exceeds eight",
        ));
    }
    Ok(if indices.is_empty() {
        Selection::Scalar
    } else {
        Selection::Cell(indices.to_vec())
    })
}
