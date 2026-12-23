//! The cells of one variable that a script has written.

use super::Fault;
use super::slots::SlotMap;
use super::value::Value;

/// Cells below this index sit next to each other. Nearly every variable is a
/// scalar or a small table, and scripts read thousands of them per frame.
const NEAR: usize = 1 << 10;

pub(super) enum Cells<'a> {
    Near(Vec<Option<Value<'a>>>),
    /// A larger table, once a script writes past the near cells.
    Far(SlotMap<usize, Value<'a>>),
}

impl Default for Cells<'_> {
    fn default() -> Self {
        Self::Near(Vec::new())
    }
}

impl<'a> Cells<'a> {
    pub(super) fn get(&self, index: usize) -> Option<&Value<'a>> {
        match self {
            Self::Near(cells) => cells.get(index)?.as_ref(),
            Self::Far(cells) => cells.get(&index),
        }
    }

    pub(super) fn contains(&self, index: usize) -> bool {
        self.get(index).is_some()
    }

    /// The written cells in no particular order.
    pub(super) fn iter(&self) -> impl Iterator<Item = (usize, &Value<'a>)> {
        let (near, far) = match self {
            Self::Near(cells) => (Some(cells), None),
            Self::Far(cells) => (None, Some(cells)),
        };
        let near = near.into_iter().flatten().enumerate();
        near.filter_map(|(index, value)| Some((index, value.as_ref()?)))
            .chain(
                far.into_iter()
                    .flatten()
                    .map(|(&index, value)| (index, value)),
            )
    }

    /// Makes room for a script that is about to write `count` cells.
    pub(super) fn reserve(&mut self, count: usize) -> Result<(), Fault> {
        match self {
            Self::Near(cells) => cells.try_reserve(count.min(NEAR).saturating_sub(cells.len())),
            Self::Far(cells) => {
                return cells.try_reserve(count).map_err(Fault::Allocation);
            }
        }
        .map_err(Fault::Allocation)
    }

    pub(super) fn insert(&mut self, index: usize, value: Value<'a>) -> Result<(), Fault> {
        if let Self::Near(cells) = self {
            if let Some(cell) = cells.get_mut(index) {
                *cell = Some(value);
                return Ok(());
            }
            if index < NEAR {
                let more = index + 1 - cells.len();
                if index == 0 {
                    cells.try_reserve_exact(more)
                } else {
                    cells.try_reserve(more)
                }
                .map_err(Fault::Allocation)?;
                cells.resize(index, None);
                cells.push(Some(value));
                return Ok(());
            }
            let mut far = SlotMap::default();
            far.try_reserve(cells.iter().flatten().count() + 1)
                .map_err(Fault::Allocation)?;
            let near = std::mem::take(cells).into_iter().enumerate();
            far.extend(near.filter_map(|(index, value)| Some((index, value?))));
            *self = Self::Far(far);
        }
        if let Self::Far(cells) = self {
            cells.try_reserve(1).map_err(Fault::Allocation)?;
            cells.insert(index, value);
        }
        Ok(())
    }

    pub(super) fn remove(&mut self, index: usize) {
        match self {
            Self::Near(cells) => {
                if let Some(cell) = cells.get_mut(index) {
                    *cell = None;
                }
            }
            Self::Far(cells) => {
                cells.remove(&index);
            }
        }
    }

    pub(super) fn clear(&mut self) {
        match self {
            Self::Near(cells) => cells.clear(),
            Self::Far(cells) => cells.clear(),
        }
    }

    /// Drops the cells from `length` on.
    pub(super) fn truncate(&mut self, length: usize) {
        match self {
            Self::Near(cells) => cells.truncate(length),
            Self::Far(cells) => cells.retain(|&index, _| index < length),
        }
    }

    /// Opens an unwritten cell at `start`, or takes that cell out, in a table
    /// of `length` cells. The cells after it move by one.
    pub(super) fn shift(&mut self, start: usize, length: usize, insert: bool) -> Result<(), Fault> {
        match self {
            Self::Near(cells) => {
                if start < cells.len() {
                    if insert {
                        cells.try_reserve(1).map_err(Fault::Allocation)?;
                        cells.insert(start, None);
                    } else {
                        cells.remove(start);
                    }
                }
                cells.truncate(length);
            }
            Self::Far(cells) => {
                let mut shifted = SlotMap::default();
                shifted
                    .try_reserve(cells.len())
                    .map_err(Fault::Allocation)?;
                for (index, value) in cells.drain() {
                    if index < start {
                        shifted.insert(index, value);
                    } else if insert && index + 1 < length {
                        shifted.insert(index + 1, value);
                    } else if !insert && index > start {
                        shifted.insert(index - 1, value);
                    }
                }
                *cells = shifted;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(cells: &Cells<'_>) -> Vec<(usize, i64)> {
        let mut all: Vec<_> = cells
            .iter()
            .map(|(index, value)| (index, value.int().unwrap()))
            .collect();
        all.sort_unstable();
        all
    }

    #[test]
    fn near_and_far_cells_behave_the_same() {
        let length = NEAR + 10;
        // The same writes, with and without a first one that is far away.
        let mut near = Cells::default();
        let mut far = Cells::default();
        far.insert(NEAR, Value::Integer(0)).unwrap();
        far.remove(NEAR);
        assert!(matches!(far, Cells::Far(_)));
        for cells in [&mut near, &mut far] {
            for index in [3, 0, 7, 40] {
                cells.insert(index, Value::Integer(index as i64)).unwrap();
            }
            cells.remove(7);
            cells.remove(9999);
            assert!(!cells.contains(7) && !cells.contains(5) && cells.contains(40));
            cells.shift(3, length, true).unwrap();
            assert_eq!(written(cells), [(0, 0), (4, 3), (41, 40)]);
            cells.shift(4, length, false).unwrap();
            cells.shift(2, length, false).unwrap();
            assert_eq!(written(cells), [(0, 0), (39, 40)]);
            cells.shift(39, 40, true).unwrap();
            assert_eq!(written(cells), [(0, 0)]);
            cells.insert(30, Value::Integer(5)).unwrap();
            cells.truncate(30);
            assert_eq!(written(cells), [(0, 0)]);
        }
        assert!(matches!(near, Cells::Near(_)));
        near.insert(NEAR + 2, Value::Integer(8)).unwrap();
        assert!(matches!(near, Cells::Far(_)));
        assert_eq!(written(&near), [(0, 0), (NEAR + 2, 8)]);
        near.clear();
        assert_eq!(written(&near), []);
    }
}
