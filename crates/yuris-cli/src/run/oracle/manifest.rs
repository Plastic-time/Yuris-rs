//! Per-game WAIT targets and sampled fields for offline oracle runs.
use std::{collections::BTreeSet, io, str::FromStr};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Manifest {
    pub wait: WaitPoint,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WaitPoint {
    pub script: u32,
    pub index: u32,
    pub offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Field {
    Integer {
        script: u32,
        slot: u16,
    },
    Bytes {
        script: u32,
        slot: u16,
        max_bytes: usize,
    },
    Matrix {
        script: u32,
        slot: u16,
        rows: u32,
        columns: u32,
    },
}

pub(super) fn parse(bytes: &[u8]) -> io::Result<Manifest> {
    if bytes.len() > 64 * 1024 {
        return Err(invalid("oracle manifest exceeds 64 KiB"));
    }
    let text =
        std::str::from_utf8(bytes).map_err(|_| invalid("oracle manifest is not valid UTF-8"))?;
    let mut lines = text.split_inclusive('\n').map(|line| {
        if let Some(line) = line.strip_suffix('\n') {
            line.strip_suffix('\r').unwrap_or(line)
        } else {
            line
        }
    });
    if lines.next() != Some("YURIS_ORACLE\t1") {
        return Err(invalid("expected YURIS_ORACLE version 1 manifest"));
    }

    let mut wait = None;
    let mut fields = Vec::new();
    let mut slots = BTreeSet::new();
    for line in lines {
        let values: Vec<_> = line.split('\t').collect();
        let field = match values.as_slice() {
            ["wait", script, index, offset] => {
                if wait.is_some() {
                    return Err(invalid("oracle manifest contains multiple wait records"));
                }
                wait = Some(WaitPoint {
                    script: decimal(script)?,
                    index: decimal(index)?,
                    offset: decimal(offset)?,
                });
                continue;
            }
            ["integer", script, slot] => Field::Integer {
                script: decimal(script)?,
                slot: decimal(slot)?,
            },
            ["bytes", script, slot, max_bytes] => {
                let max_bytes = decimal(max_bytes)?;
                if max_bytes > 1024 * 1024 {
                    return Err(invalid("oracle byte field exceeds 1 MiB"));
                }
                Field::Bytes {
                    script: decimal(script)?,
                    slot: decimal(slot)?,
                    max_bytes,
                }
            }
            ["matrix", script, slot, rows, columns] => {
                let rows: u32 = decimal(rows)?;
                let columns = decimal(columns)?;
                if rows == 0
                    || columns == 0
                    || rows
                        .checked_mul(columns)
                        .is_none_or(|size| size > 1024 * 1024)
                {
                    return Err(invalid("oracle matrix must contain 1..=1048576 elements"));
                }
                Field::Matrix {
                    script: decimal(script)?,
                    slot: decimal(slot)?,
                    rows,
                    columns,
                }
            }
            _ => return Err(invalid("unknown oracle manifest record or column count")),
        };
        let slot = match &field {
            Field::Integer { slot, .. }
            | Field::Bytes { slot, .. }
            | Field::Matrix { slot, .. } => *slot,
        };
        if !slots.insert(slot) {
            return Err(invalid("oracle manifest slots must be unique"));
        }
        if fields.len() == 32 {
            return Err(invalid("oracle manifest exceeds 32 fields"));
        }
        fields.push(field);
    }
    let wait = wait.ok_or_else(|| invalid("oracle manifest requires one wait record"))?;
    if fields.is_empty() {
        return Err(invalid("oracle manifest requires at least one field"));
    }
    Ok(Manifest { wait, fields })
}

fn decimal<T: FromStr>(value: &str) -> io::Result<T> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid(
            "oracle manifest values must be unsigned decimal integers",
        ));
    }
    value
        .parse()
        .map_err(|_| invalid("oracle manifest integer is out of range"))
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::{Field, WaitPoint, parse};
    use std::io;

    fn manifest(records: &str) -> String {
        format!("YURIS_ORACLE\t1\nwait\t7\t3\t16\n{records}")
    }

    fn invalid(bytes: &[u8]) {
        assert_eq!(
            parse(bytes).expect_err("invalid manifest accepted").kind(),
            io::ErrorKind::InvalidData,
            "{bytes:?}",
        );
    }

    #[test]
    fn parses_all_record_types_in_input_order() {
        let input = manifest("bytes\t11\t9\t255\ninteger\t11\t2\nmatrix\t0\t12\t2\t3\n");
        let parsed = parse(input.as_bytes()).unwrap();
        assert_eq!(
            parsed.wait,
            WaitPoint {
                script: 7,
                index: 3,
                offset: 16,
            }
        );
        assert_eq!(
            parsed.fields,
            vec![
                Field::Bytes {
                    script: 11,
                    slot: 9,
                    max_bytes: 255,
                },
                Field::Integer {
                    script: 11,
                    slot: 2,
                },
                Field::Matrix {
                    script: 0,
                    slot: 12,
                    rows: 2,
                    columns: 3,
                },
            ]
        );
    }

    #[test]
    fn accepts_crlf_without_a_final_newline() {
        let lf = manifest("integer\t1\t0");
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(
            parse(lf.as_bytes()).unwrap(),
            parse(crlf.as_bytes()).unwrap()
        );
    }

    #[test]
    fn accepts_wait_after_fields() {
        let input = b"YURIS_ORACLE\t1\ninteger\t1\t2\nwait\t7\t3\t16\n";
        assert_eq!(
            parse(input).unwrap(),
            parse(manifest("integer\t1\t2\n").as_bytes()).unwrap()
        );
    }

    #[test]
    fn requires_the_exact_header() {
        for header in [
            "",
            "YURIS_ORACLE",
            "YURIS_ORACLE\t2",
            "YURIS_ORACLE\t01",
            " YURIS_ORACLE\t1",
            "YURIS_ORACLE\t1\t",
            "\u{feff}YURIS_ORACLE\t1",
        ] {
            invalid(format!("{header}\nwait\t0\t0\t0\ninteger\t0\t0\n").as_bytes());
        }
    }

    #[test]
    fn requires_exactly_one_wait_and_at_least_one_field() {
        for input in [
            "",
            "YURIS_ORACLE\t1\ninteger\t0\t0\n",
            "YURIS_ORACLE\t1\nwait\t0\t0\t0\n",
            "YURIS_ORACLE\t1\nwait\t0\t0\t0\nwait\t0\t0\t0\ninteger\t0\t0\n",
        ] {
            invalid(input.as_bytes());
        }
    }

    #[test]
    fn rejects_unknown_records_and_wrong_column_counts() {
        for record in [
            "",
            "unknown\t1\t2",
            "integer\t1",
            "integer\t1\t2\t3",
            "bytes\t1\t2",
            "bytes\t1\t2\t3\t4",
            "matrix\t1\t2\t3",
            "matrix\t1\t2\t3\t4\t5",
            "wait\t1\t2",
            "wait\t1\t2\t3\t4",
        ] {
            invalid(manifest(&format!("integer\t0\t0\n{record}\n")).as_bytes());
        }
    }

    #[test]
    fn accepts_the_unsigned_integer_boundaries() {
        let input = b"YURIS_ORACLE\t1\nwait\t4294967295\t4294967295\t18446744073709551615\ninteger\t4294967295\t65535\n";
        let parsed = parse(input).unwrap();
        assert_eq!(parsed.wait.script, u32::MAX);
        assert_eq!(parsed.wait.index, u32::MAX);
        assert_eq!(parsed.wait.offset, u64::MAX);
        assert_eq!(
            parsed.fields,
            vec![Field::Integer {
                script: u32::MAX,
                slot: u16::MAX
            }]
        );
    }

    #[test]
    fn rejects_non_decimal_values() {
        for value in ["", "+1", "-1", "0x1", " 1", "1 ", "1.0", "１", "1\r2"] {
            for record in [
                format!("integer\t{value}\t1"),
                format!("integer\t1\t{value}"),
                format!("bytes\t1\t1\t{value}"),
                format!("matrix\t1\t1\t{value}\t1"),
                format!("matrix\t1\t1\t1\t{value}"),
            ] {
                invalid(manifest(&format!("{record}\t\n")).as_bytes());
                invalid(manifest(&record).as_bytes());
            }
            for record in [
                format!("wait\t{value}\t1\t1"),
                format!("wait\t1\t{value}\t1"),
                format!("wait\t1\t1\t{value}"),
            ] {
                invalid(format!("YURIS_ORACLE\t1\n{record}\ninteger\t0\t0").as_bytes());
            }
        }
    }

    #[test]
    fn rejects_numeric_overflow() {
        for record in [
            "integer\t4294967296\t1",
            "integer\t1\t65536",
            "bytes\t4294967296\t1\t1",
            "bytes\t1\t65536\t1",
            "bytes\t1\t1\t18446744073709551616",
            "matrix\t4294967296\t1\t1\t1",
            "matrix\t1\t65536\t1\t1",
            "matrix\t1\t1\t4294967296\t1",
            "matrix\t1\t1\t1\t4294967296",
        ] {
            invalid(manifest(record).as_bytes());
        }
        for record in [
            "wait\t4294967296\t1\t1",
            "wait\t1\t4294967296\t1",
            "wait\t1\t1\t18446744073709551616",
        ] {
            invalid(format!("YURIS_ORACLE\t1\n{record}\ninteger\t0\t0").as_bytes());
        }
    }

    #[test]
    fn rejects_duplicate_slots_across_scripts_and_types() {
        for record in ["integer\t2\t9", "bytes\t2\t9\t0", "matrix\t2\t9\t1\t1"] {
            invalid(manifest(&format!("integer\t1\t9\n{record}")).as_bytes());
        }
    }

    #[test]
    fn accepts_zero_and_one_mebibyte_byte_caps() {
        let parsed = parse(manifest("bytes\t0\t0\t0\nbytes\t0\t1\t1048576").as_bytes()).unwrap();
        assert_eq!(
            parsed.fields,
            vec![
                Field::Bytes {
                    script: 0,
                    slot: 0,
                    max_bytes: 0
                },
                Field::Bytes {
                    script: 0,
                    slot: 1,
                    max_bytes: 1_048_576
                },
            ]
        );
        invalid(manifest("bytes\t0\t0\t1048577").as_bytes());
    }

    #[test]
    fn accepts_the_matrix_element_limit() {
        for (rows, columns) in [(1, 1_048_576), (1024, 1024), (1_048_576, 1)] {
            assert!(
                parse(manifest(&format!("matrix\t0\t0\t{rows}\t{columns}")).as_bytes()).is_ok()
            );
        }
    }

    #[test]
    fn rejects_empty_oversized_and_overflowing_matrices() {
        for (rows, columns) in [
            (0_u32, 1_u32),
            (1, 0),
            (1, 1_048_577),
            (1024, 1025),
            (65536, 65536),
            (u32::MAX, u32::MAX),
        ] {
            invalid(manifest(&format!("matrix\t0\t0\t{rows}\t{columns}")).as_bytes());
        }
    }

    #[test]
    fn accepts_thirty_two_fields_but_rejects_thirty_three() {
        let records: String = (0..32)
            .map(|slot| format!("integer\t0\t{slot}\n"))
            .collect();
        assert_eq!(
            parse(manifest(&records).as_bytes()).unwrap().fields.len(),
            32
        );
        invalid(manifest(&format!("{records}integer\t0\t32\n")).as_bytes());
    }

    #[test]
    fn enforces_the_manifest_file_size_limit() {
        let prefix = "YURIS_ORACLE\t1\nwait\t0\t0\t";
        let suffix = "\ninteger\t0\t0\n";
        let input = format!(
            "{prefix}{}{suffix}",
            "0".repeat(65_536 - prefix.len() - suffix.len())
        );
        assert_eq!(input.len(), 65_536);
        assert!(parse(input.as_bytes()).is_ok());
        let mut too_large = input;
        too_large.insert(prefix.len(), '0');
        invalid(too_large.as_bytes());
    }

    #[test]
    fn rejects_invalid_utf8() {
        let mut input = manifest("integer\t0\t0").into_bytes();
        input.push(0xff);
        invalid(&input);
    }
}
