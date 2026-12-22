use std::rc::Rc;

use super::value::{Place, Selection};

/// Local calendar fields in script order: year, month, day, weekday (Sunday
/// is zero), hour, minute, second and millisecond.
pub trait CalendarSource {
    fn local_fields(&self) -> [u16; 8];
}

pub(super) struct Calendar {
    source: Rc<dyn CalendarSource>,
    startup: [u16; 8],
}

impl Calendar {
    pub(super) fn new(source: Rc<dyn CalendarSource>) -> Self {
        let startup = source.local_fields();
        Self { source, startup }
    }

    pub(super) fn read(&self, place: &Place) -> Option<i64> {
        if place.prefix != b'@' || place.slot != 0 {
            return None;
        }
        let Selection::Cell(indices) = &place.selection else {
            return None;
        };
        let &[row @ 0..=1, column @ 0..=7] = indices.as_slice() else {
            return None;
        };
        let fields = if row == 0 {
            self.source.local_fields()
        } else {
            self.startup
        };
        Some(i64::from(fields[column as usize]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Clock(Cell<[u16; 8]>);
    impl CalendarSource for Clock {
        fn local_fields(&self) -> [u16; 8] {
            self.0.get()
        }
    }

    #[test]
    fn local_time_is_live_and_startup_time_is_frozen() {
        let initial = [2026, 12, 31, 4, 23, 59, 59, 999];
        let later = [2027, 1, 1, 5, 0, 0, 0, 123];
        let clock = Rc::new(Clock(Cell::new(initial)));
        let calendar = Calendar::new(clock.clone());
        clock.0.set(later);
        for (row, expected) in [(0, later), (1, initial)] {
            for (column, value) in expected.into_iter().enumerate() {
                let place = Place {
                    slot: 0,
                    prefix: b'@',
                    selection: Selection::Cell([row, column as i64].into()),
                };
                assert_eq!(calendar.read(&place), Some(i64::from(value)));
            }
        }
    }

    #[test]
    fn calendar_reads_do_not_replace_the_declared_shadow_storage() {
        use crate::vm::value::Value;
        use crate::vm::*;
        use crate::ybn::{Commands, Labels, Variable, VariableInitial, VariableScope, Variables};
        use std::collections::HashMap;
        let scripts = HashMap::new();
        let commands = Commands {
            reserved: 0,
            commands: vec![],
            trailing: &[],
        };
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![],
        };
        let variables = Variables {
            variables: vec![Variable {
                scope: VariableScope::Global,
                extension: 0,
                script_id: 1,
                slot: 0,
                dimensions: vec![2, 8],
                initial: VariableInitial::Integer(0),
            }],
        };
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        };
        let mut state = crate::vm::ymv::tests::state(&program, 555);
        state.calendar = Some(Calendar::new(Rc::new(Clock(Cell::new([
            2026, 12, 6, 0, 16, 0, 0, 1,
        ])))));
        let place = Place {
            prefix: b'@',
            slot: 0,
            selection: Selection::Cell([0, 0].into()),
        };
        program
            .store(&mut state, 1, &place, Value::Integer(99))
            .unwrap();
        assert_eq!(
            program.read(&state, 1, &place).unwrap(),
            Value::Integer(2026)
        );
        assert_eq!(
            program
                .variable_mut(&mut state, 1, 0)
                .unwrap()
                .read(&place)
                .unwrap(),
            Value::Integer(99)
        );
    }
}
