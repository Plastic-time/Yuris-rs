use super::{Command, Temp, inline_script, run_bundle, script_with_arguments, success};

const COMMANDS: &[u8] = b"LET\0\0MATH3D\0\x02INT\0\0\0FLT\0\0\0_\0\x01\0\0\0END\0\0";
const INT: [u8; 2] = 1000u16.to_le_bytes();
const FLT: [u8; 2] = 1001u16.to_le_bytes();
const PI: [u8; 6] = *b"H\x03\0@\x0a\0";

#[derive(Default)]
struct Fixture {
    code: Vec<[u8; 2]>,
    args: Vec<(u16, u8, u32, u32)>,
    data: Vec<u8>,
}

impl Fixture {
    fn emit(&mut self, opcode: u8, operands: &[(u16, &[u8])]) {
        self.emit_typed(opcode, 1, operands);
    }

    /// The compiler types a floating expression 2, which selects the
    /// floating stack.
    fn emit_typed(&mut self, opcode: u8, value_type: u8, operands: &[(u16, &[u8])]) {
        self.code.push([opcode, operands.len() as u8]);
        for &(id, bytes) in operands {
            self.args
                .push((id, value_type, bytes.len() as u32, self.data.len() as u32));
            self.data.extend(bytes);
        }
    }

    fn run(mut self, version: u32, variables: &[u8]) -> String {
        self.emit(3, &[]);
        let folder = Temp::new();
        let script = if matches!(version, 247 | 290) {
            inline_script(version, &self.code, self.args, &self.data).0
        } else {
            let code: Vec<_> = self.code.iter().map(|&[op, n]| [op, n, 0, 0]).collect();
            let mut script = script_with_arguments(&code, self.args.into_iter(), &self.data);
            script[4..8].copy_from_slice(&version.to_le_bytes());
            script
        };
        run_bundle(
            &folder.0,
            version,
            4,
            COMMANDS,
            &[("SYSTEM_START", 0)],
            variables,
            script,
        );
        success(
            Command::new(env!("CARGO_BIN_EXE_yuris"))
                .arg("run")
                .arg(&folder.0)
                .output()
                .unwrap(),
        )
    }
}

fn cell([lo, hi]: [u8; 2], index: u8) -> [u8; 14] {
    [b'V', 3, 0, b'@', lo, hi, b'B', 1, 0, index, b')', 1, 0, 0]
}

fn float(value: f64) -> [u8; 11] {
    let mut token = *b"F\x08\0\0\0\0\0\0\0\0\0";
    token[3..].copy_from_slice(&value.to_le_bytes());
    token
}

fn integer(value: i16) -> [u8; 5] {
    let [lo, hi] = value.to_le_bytes();
    [b'W', 2, 0, lo, hi]
}

fn variables(int_len: u32, float_len: u32) -> Vec<u8> {
    let mut variables = vec![2, 0];
    for (slot, kind, len) in [(INT, 1, int_len), (FLT, 2, float_len)] {
        variables.extend([1, 0, 0, 0, slot[0], slot[1], kind, 1]);
        variables.extend(len.to_le_bytes());
        variables.extend([0; 8]);
    }
    variables
}

fn project(version: u32, int_len: u32, float_len: u32, ints: [i16; 8], operands: u8) -> String {
    let mut vm = Fixture::default();
    for (index, value) in (0..).zip(ints).take(int_len as usize) {
        vm.emit(0, &[(0, &cell(INT, index)), (0, &integer(value))]);
    }
    let inputs = [
        0., 0., 0., 10., 20., 25., 100., 120., 90., 4., 6., 8., 12., 20., 28., 190., 50., 75., 12.,
        8., 200., 50., 6., 8., 290., 5., 9., 140., 8., 4., 25., -999., -999., -999., -999., 123.,
    ];
    for (index, value) in (0..).zip(inputs).take(float_len as usize) {
        vm.emit_typed(0, 2, &[(0, &cell(FLT, index)), (0, &float(value))]);
    }
    let [i, j] = INT;
    let [x, y] = FLT;
    let int = [b'v', 3, 0, b'@', i, j];
    let flt = [b'v', 3, 0, b'@', x, y];
    let supplied: &[(u16, &[u8])] = match operands {
        0 => &[(0, &int)],
        1 => &[(1, &flt)],
        _ => &[(0, &int), (1, &flt)],
    };
    vm.emit(1, supplied);
    for index in 31..float_len {
        vm.emit_typed(2, 2, &[(0, &cell(FLT, index as u8))]);
    }
    vm.run(version, &variables(int_len, float_len))
}

#[test]
fn math3d_projects_equal_groups_and_preserves_the_cell_after_the_outputs() {
    // Camera zoom 2 and sprite zoom 1. The center, camera and pivot
    // contributions on X are 416 + (96 - 36) * 2 + 6.
    for version in [481, 555] {
        assert_eq!(
            project(version, 8, 36, [0, 0, 0, 0, 0, 800, 600, 0], 2),
            "542\n512\n50\n75\n123\n",
            "YSTB {version}"
        );
    }
}

#[test]
fn math3d_uses_the_first_reference_for_zero_mode() {
    // Restore the shared offset (8,12), then add (28,6) at zoom 1.
    for version in [481, 555] {
        assert_eq!(
            project(version, 8, 35, [0, 1, 0, 0, 0, 800, 600, 0], 2),
            "578\n530\n50\n75\n",
            "YSTB {version}"
        );
    }
}

#[test]
fn math3d_uses_the_second_reference_for_nonzero_mode() {
    // Sprite zoom 1/2 replaces zoom 1. The reference contributes
    // ((20+6)*2-12-5)/2 and ((28+8)/2-8-9)/2.
    for version in [481, 555] {
        assert_eq!(
            project(version, 8, 35, [0, 1, 0, 0, 1, 800, 600, 0], 2),
            "564.5\n523.5\n25\n37.5\n",
            "YSTB {version}"
        );
    }
}

#[test]
fn math3d_screen_space_bypasses_the_projection() {
    for version in [481, 555] {
        assert_eq!(
            project(version, 8, 35, [0, 1, 0, 0, 1, 800, 600, 1], 2),
            "14\n22\n50\n75\n",
            "YSTB {version}"
        );
    }
}

#[test]
fn math3d_halves_an_odd_canvas_without_dropping_the_remainder() {
    for version in [481, 555] {
        assert_eq!(
            project(version, 8, 35, [0, 0, 0, 0, 0, 801, 599, 0], 2),
            "542.5
511.5
50
75
",
            "YSTB {version}"
        );
    }
}

#[test]
fn math3d_tests_its_flags_against_zero_and_its_groups_for_equality() {
    for version in [481, 555] {
        for flag in [2, -1] {
            assert_eq!(
                project(version, 8, 35, [0, 1, 0, 0, 1, 800, 600, flag], 2),
                "14
22
50
75
",
                "YSTB {version}, screen space {flag}"
            );
            assert_eq!(
                project(version, 8, 35, [0, 1, 0, 0, flag, 800, 600, 0], 2),
                "564.5
523.5
25
37.5
",
                "YSTB {version}, reference mode {flag}"
            );
        }
        for groups in [(0, 1), (1, 0), (-1, 0)] {
            assert_eq!(
                project(
                    version,
                    8,
                    35,
                    [0, groups.0, groups.1, 0, 0, 800, 600, 0],
                    2
                ),
                "578
530
50
75
",
                "YSTB {version}, groups {groups:?}"
            );
        }
        assert_eq!(
            project(version, 8, 35, [0, 3, 3, 0, 0, 800, 600, 0], 2),
            "542
512
50
75
",
            "YSTB {version}, equal groups"
        );
    }
}

#[test]
fn math3d_uses_zero_for_absent_inputs_and_writes_only_in_range() {
    for version in [481, 555] {
        assert_eq!(
            project(version, 2, 33, [0, 1, 0, 0, 0, 0, 0, 0], 2),
            "178\n230\n",
            "YSTB {version}"
        );
    }
}

#[test]
fn math3d_with_either_operand_absent_preserves_the_array() {
    for version in [481, 555] {
        for operands in [0, 1] {
            assert_eq!(
                project(version, 8, 35, [0; 8], operands),
                "-999\n-999\n-999\n-999\n",
                "YSTB {version}, supplied operand {operands}"
            );
        }
    }
}

#[test]
fn system_pi_is_a_read_only_double_in_every_supported_version() {
    for version in [247, 290, 481, 500, 555] {
        let mut vm = Fixture::default();
        vm.emit(2, &[(0, &PI)]);
        vm.emit(0, &[(0, &PI), (0, &integer(0))]);
        vm.emit(2, &[(0, &PI)]);
        // These operands request the floating getter, including the ignored
        // floating assignment. Type 1 selects the distinct integer getter.
        for argument in &mut vm.args {
            argument.1 = 2;
        }
        assert_eq!(
            vm.run(version, &[0, 0]),
            "3.141592653589793\n3.141592653589793\n",
            "YSTB {version}"
        );
    }
}
