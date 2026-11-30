const V247: u8 = 1;
const V290: u8 = 2;
const V481: u8 = 4;
const V500: u8 = 8;
const V555: u8 = 16;
const ALL: u8 = V247 | V290 | V481 | V500 | V555;
const LATER: u8 = V290 | V481 | V500 | V555;
const MODERN: u8 = V481 | V500 | V555;
const ADVANCED: u8 = V481 | V555;

// Native presence-chain order, not YSCM argument order. TEXT and BNO continue.
// 481 checks BLUR4 after BLUR6 and never dispatches its ROTATION2 field.
const ORDER: &[(&[u8], u8)] = &[
    (b"SIZE", ALL),
    (b"SIZE2", ALL),
    (b"SIZE3", ALL),
    (b"SIZE4", LATER),
    (b"SIZE5", LATER),
    (b"ROTATION", ALL),
    (b"ROTATION2", V555),
    (b"SAIDO", ALL),
    (b"MEIDO", ALL),
    (b"SEPIA", LATER),
    (b"AKARUSA", ALL),
    (b"MONO", ALL),
    (b"VERTICAL", ALL),
    (b"HORIZONTAL", ALL),
    (b"MOSAIC", ALL),
    (b"BLUR", ALL),
    (b"BLUR2", ADVANCED),
    (b"BLUR3", ADVANCED),
    (b"BLUR4", V555),
    (b"BLUR5", ADVANCED),
    (b"BLUR6", ADVANCED),
    (b"BLUR4", V481),
    (b"DIFFUSION", ALL),
    (b"RASTER", ADVANCED),
    (b"RASTER2", ADVANCED),
    (b"RASTER3", ADVANCED),
    (b"WHIRLPOOL", ADVANCED),
    (b"REVERSE", ALL),
    (b"RECTPAINT", ALL),
    (b"RECTPAINT2", LATER),
    (b"RECTPAINT3", LATER),
    (b"GRADATION", V555),
    (b"BNO", MODERN),
    (b"TEXT", ALL),
    (b"MERGE", ALL),
    (b"MERGE2", LATER),
    (b"TRANSITION", LATER),
    (b"TRANSITION2", ADVANCED),
    (b"XOR", LATER),
    (b"AND", LATER),
    (b"TRIM", LATER),
    (b"RESIZE", LATER),
    (b"COPY", ALL),
    (b"COPY2", ALL),
    (b"SWAP", ALL),
    (b"SWAP2", ALL),
    (b"TEXCOPY", MODERN),
    (b"TEXSSCOPY", ADVANCED),
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CgActPlan {
    prefix: [Option<&'static [u8]>; 2],
    pub terminal: Option<&'static [u8]>,
    pub reset_bank: bool,
}

impl CgActPlan {
    pub fn prefix(self) -> impl Iterator<Item = &'static [u8]> {
        self.prefix.into_iter().flatten()
    }
}

fn version_bit(version: u32) -> u8 {
    match version {
        247 => V247,
        290 => V290,
        481 => V481,
        500 => V500,
        555 => V555,
        _ => 0,
    }
}

/// Native operations for valid, evaluated CGACT operands. Values do not select
/// operations: a supplied zero has the same presence as a supplied one.
pub fn cgact_operations(version: u32, present: impl Fn(&[u8]) -> bool) -> CgActPlan {
    let version = version_bit(version);
    let mut plan = CgActPlan::default();
    for &(name, versions) in ORDER {
        if versions & version == 0 || !present(name) {
            continue;
        }
        match name {
            b"BNO" => plan.prefix[0] = Some(name),
            b"TEXT" => plan.prefix[1] = Some(name),
            _ => {
                plan.terminal = Some(name);
                return plan;
            }
        }
    }
    plan.reset_bank = version & MODERN != 0;
    plan
}

pub fn cgact_field(version: u32, name: &[u8]) -> bool {
    let bit = version_bit(version);
    ORDER
        .iter()
        .any(|&(field, versions)| versions & bit != 0 && field == name)
        || version == 481 && name == b"ROTATION2"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::{VisualCommand, VisualOperand, VisualResult};

    #[test]
    fn cgact_all_native_pairs_preserve_prefixes_terminal_order_and_zero_presence() {
        let mut counts = [0; 5];
        let mut fields_of = [const { std::collections::BTreeSet::new() }; 5];
        for line in include_str!("cgact_pairs.csv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .skip(1)
        {
            let fields: Vec<_> = line.split(',').collect();
            assert_eq!(fields.len(), 6);
            let version = fields[0].parse().unwrap();
            let slot = [247, 290, 481, 500, 555]
                .iter()
                .position(|&v| v == version)
                .unwrap();
            counts[slot] += 1;
            fields_of[slot].extend([fields[1].as_bytes(), fields[2].as_bytes()]);
            let expected = (fields[3] != "-").then(|| fields[3].as_bytes());
            let prefix: Vec<_> = fields[4]
                .split('+')
                .filter(|&field| field != "-")
                .map(str::as_bytes)
                .collect();
            for reverse in [false, true] {
                for value in [0, 1] {
                    let names = if reverse {
                        [fields[2], fields[1]]
                    } else {
                        [fields[1], fields[2]]
                    };
                    let command = VisualCommand {
                        name: b"CGACT",
                        operands: names
                            .map(|name| {
                                VisualOperand::new(name.as_bytes(), VisualResult::Integer(value))
                            })
                            .into(),
                    };
                    let plan = cgact_operations(version, |field| command.operand(field).is_some());
                    assert_eq!(
                        plan.terminal, expected,
                        "{line}, reverse={reverse}, value={value}"
                    );
                    assert_eq!(plan.prefix().collect::<Vec<_>>(), prefix, "{line}");
                    assert_eq!(plan.reset_bank, fields[5] == "1", "{line}");
                    assert!(
                        names
                            .into_iter()
                            .all(|name| cgact_field(version, name.as_bytes()))
                    );
                }
            }
        }
        assert_eq!(counts, [210, 496, 1035, 561, 1081]);
        // A build has no operation that its own table does not list.
        for (version, listed) in [247, 290, 481, 500, 555].into_iter().zip(&fields_of) {
            for &(name, _) in ORDER {
                assert_eq!(
                    cgact_field(version, name),
                    listed.contains(name),
                    "{version} {}",
                    name.escape_ascii()
                );
            }
        }
    }
}
