use super::c3::{Fixture, integer, string};
use super::success;

#[test]
fn packed_asset_lists_keep_archive_indices_used_by_saved_scene_numbers() {
    for (command, mixed) in [(21, false), (24, false), (21, true), (24, true)] {
        let mut vm = Fixture::default();
        let mut variables = 2u16.to_le_bytes().to_vec();
        variables.extend([1, 0, 0, 0, 14, 0, 3, 1]);
        variables.extend(8u32.to_le_bytes());
        variables.extend(0u16.to_le_bytes());
        variables.extend([1, 0, 0, 0, 15, 0, 1, 0]);
        variables.extend(0i64.to_le_bytes());
        vm.variables = Some(variables);
        vm.packed = vec![
            ("order\\zeta.dat", vec![1]),
            ("order\\beta.dat", vec![2]),
            ("order\\ZETA.dat", vec![3]),
            ("order\\sub\\x2.dat", vec![4]),
        ];
        if mixed {
            vm.assets.push(("ysbin/order/alpha.dat".into(), vec![5]));
        }
        vm.emit(
            "PRODUCT",
            &[("COM", integer(command)), ("PSTR", string("ysbin/order/"))],
        );
        vm.emit("_", &[("", b"H\x03\0@\x0f\0".to_vec())]);
        for index in 0..if mixed { 3 } else { 2 } {
            let mut cell = b"V\x03\0$\x0e\0".to_vec();
            cell.extend(integer(index));
            cell.extend(b")\x01\0\0");
            vm.emit("_", &[("", cell)]);
        }
        let output = success(vm.execute_version(555, false).0);
        let expected = match (command, mixed) {
            (21, false) => "2\nzeta.dat\nbeta.dat\n",
            (24, false) => "2\nysbin\\order\\zeta.dat\nysbin\\order\\beta.dat\n",
            (21, true) => "3\nalpha.dat\nbeta.dat\nzeta.dat\n",
            _ => "3\nysbin\\order\\alpha.dat\nysbin\\order\\beta.dat\nysbin\\order\\zeta.dat\n",
        };
        assert_eq!(output, expected, "COM={command}, mixed={mixed}");
    }
}
