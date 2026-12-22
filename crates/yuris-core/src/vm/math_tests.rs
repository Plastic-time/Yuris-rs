use super::*;
use crate::ybn::{VariableInitial, VariableScope};

#[test]
fn math_results_follow_the_actual_variable_and_register_types() {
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
        variables: vec![
            (1000, vec![2], VariableInitial::Integer(9)),
            (1001, vec![], VariableInitial::Float(9.)),
            (1002, vec![0], VariableInitial::Integer(9)),
        ]
        .into_iter()
        .map(|(slot, dimensions, initial)| crate::ybn::Variable {
            scope: VariableScope::Global,
            extension: 0,
            script_id: 1,
            slot,
            dimensions,
            initial,
        })
        .collect(),
    };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    let result = crate::math::Result {
        float: 1.,
        integer: Some(0),
    };
    for version in [247, 290, 481, 500, 555] {
        let mut state = ymv::tests::state(&program, version);
        let place = |slot, selection| Place {
            slot,
            prefix: b'@',
            selection,
        };
        let array = place(1000, Selection::Array);
        program.store(&mut state, 1, &array, result).unwrap();
        for i in 0..2 {
            let cell = place(1000, Selection::Cell([i].into()));
            assert_eq!(program.read(&state, 1, &cell).unwrap(), Value::Integer(0));
        }
        // An @ reference can select float storage; its prefix is not its type.
        let scalar = place(1001, Selection::Scalar);
        program.store(&mut state, 1, &scalar, result).unwrap();
        assert_eq!(program.read(&state, 1, &scalar).unwrap(), Value::Float(1.));
        program
            .store(&mut state, 1, &place(1002, Selection::Array), result)
            .unwrap();
        let base = state.layout.parameters;
        for (field, expected) in [(0, Value::Integer(0)), (1, Value::Float(1.))] {
            let cell = place(base + field, Selection::Cell([1].into()));
            program.store(&mut state, 1, &cell, result).unwrap();
            assert_eq!(program.read(&state, 1, &cell).unwrap(), expected);
        }
        for (field, index) in [(3, 1), (0, 0)] {
            assert!(
                program
                    .store(
                        &mut state,
                        1,
                        &place(base + field, Selection::Cell([index].into())),
                        result
                    )
                    .is_err()
            );
        }
        // The constant and an out-of-range indexed key still ignore writes.
        program
            .store(&mut state, 1, &place(10, Selection::Scalar), result)
            .unwrap();
    }
}

#[test]
fn unclaimed_live_slots_do_not_convert_the_value() {
    let mut live = Live::new(555, &[0; 37 + 256]).unwrap();
    assert!(
        !live
            .write_integer(1001, &Selection::Scalar, || panic!(
                "unclaimed live slot consumed the result"
            ))
            .unwrap()
    );
    assert!(
        live.write_integer(144, &Selection::Cell([1024].into()), || panic!(
            "ignored indexed key consumed the result"
        ))
        .unwrap()
    );
}
