use super::c3::Fixture;
use super::success;

#[test]
fn runtime_calendar_has_current_and_startup_local_date_fields() {
    for version in [247, 290, 481, 500, 555] {
        let mut vm = Fixture::default();
        for row in 0..2 {
            for field in 0..8 {
                vm.emit(
                    "_",
                    &[(
                        "",
                        vec![
                            b'V', 3, 0, b'@', 0, 0, b'B', 1, 0, row, b'B', 1, 0, field, b',', 0, 0,
                            b')', 1, 0, 0,
                        ],
                    )],
                );
            }
        }
        // Slot zero is an integer array with two rows and eight columns.
        let mut variables = vec![1, 0, 1, 0, 0, 0, 0, 0, 1, 2];
        if !matches!(version, 481 | 555) {
            variables.remove(3);
        }
        variables.extend(2u32.to_le_bytes());
        variables.extend(8u32.to_le_bytes());
        variables.extend(0i64.to_le_bytes());
        vm.variables = Some(variables);
        let output = success(vm.execute_version(version, false).0);
        let values: Vec<i64> = output.lines().map(|line| line.parse().unwrap()).collect();
        assert_eq!(values.len(), 16);
        for fields in values.as_chunks::<8>().0 {
            assert!((2000..=9999).contains(&fields[0]), "{version} {fields:?}");
            assert!((1..=12).contains(&fields[1]), "{version} {fields:?}");
            assert!((1..=31).contains(&fields[2]), "{version} {fields:?}");
            assert!((0..=6).contains(&fields[3]), "{version} {fields:?}");
            assert!((0..=23).contains(&fields[4]), "{version} {fields:?}");
            assert!((0..=59).contains(&fields[5]), "{version} {fields:?}");
            assert!((0..=60).contains(&fields[6]), "{version} {fields:?}");
            assert!((0..=999).contains(&fields[7]), "{version} {fields:?}");
        }
    }
}
