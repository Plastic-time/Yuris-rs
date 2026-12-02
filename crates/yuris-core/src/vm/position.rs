use super::Fault;

const MAGIC: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
const PATH_READ_LIMIT: usize = 0x106;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct IfRecord {
    /// LOOP depth at the IF instruction (native record +0).
    pub(super) state: u8,
    /// IF instruction address (native record +4).
    pub(super) start: u32,
    /// IFEND instruction address (native record +8).
    pub(super) end: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CallRecord {
    pub(super) if_depth: u8,
    pub(super) loop_depth: u8,
    pub(super) instruction: u32,
    pub(super) script: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LoopRecord {
    /// IF depth at the LOOP instruction (native record +0).
    pub(super) state: u8,
    /// First loop body instruction address (native record +4).
    pub(super) start: u32,
    /// LOOPEND instruction address (native record +8).
    pub(super) end: u32,
    pub(super) count: i64,
    pub(super) iteration: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Script(u32),
    Path(Vec<u8>),
}

/// A task position as SCRIPTPOS stores it. Words are written as the letters
/// a to p, high nibble first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Position {
    pub(super) conditions: Vec<IfRecord>,
    pub(super) calls: Vec<CallRecord>,
    pub(super) loops: Vec<LoopRecord>,
    /// Task bytes after the IF and the LOOP records (247 +0xa4 and +0x2c0).
    /// Their role is not established. Only the fixed-array tasks save them.
    pub(super) states: [u8; 2],
    /// The source line in 247 and 290, TEXTLINE in the others.
    pub(super) line: u32,
    /// Where the task continues: a byte address after the operands in 247 and
    /// 290, an instruction number in the others.
    pub(super) instruction: u32,
    pub(super) source: Source,
}

/// How one engine stores a position.
struct Layout {
    nest: usize,
    states: bool,
    path: bool,
}

impl Layout {
    fn of(version: u32) -> Self {
        Self {
            nest: if matches!(version, 247 | 290) { 16 } else { 64 },
            states: matches!(version, 247 | 290 | 500),
            path: version != 247,
        }
    }
}

impl Position {
    /// Bytes after the position are ignored, as in the native readers.
    pub(super) fn parse(version: u32, bytes: &[u8]) -> Result<Self, Fault> {
        let layout = Layout::of(version);
        let mut input = Reader { bytes, offset: 0 };
        if input.take(MAGIC.len())? != MAGIC {
            return Err(Fault::Invalid("saved task position signature"));
        }
        let mut states = [0; 2];
        let conditions = input.records(layout.nest, |input| {
            Ok(IfRecord {
                state: input.byte()?,
                start: input.word()?,
                end: input.word()?,
            })
        })?;
        if layout.states {
            states[0] = input.byte()?;
        }
        let calls = input.records(layout.nest, |input| {
            Ok(CallRecord {
                if_depth: input.byte()?,
                loop_depth: input.byte()?,
                instruction: input.word()?,
                script: u32::from(input.word()? as u16),
            })
        })?;
        let loops = input.records(layout.nest, |input| {
            Ok(LoopRecord {
                state: input.byte()?,
                start: input.word()?,
                end: input.word()?,
                iteration: i64::from(input.word()? as i32),
                count: i64::from(input.word()? as i32),
            })
        })?;
        if layout.states {
            states[1] = input.byte()?;
        }
        let line = input.word()?;
        let instruction = input.word()?;
        let last = input.word()?;
        let source = if layout.path {
            if last > i32::MAX as u32 {
                return Err(Fault::Invalid("saved task position path length"));
            }
            // The readers clamp the length before copying (481 0x453015).
            let path = input.take((last as usize).min(PATH_READ_LIMIT))?;
            let mut copy = Vec::new();
            copy.try_reserve_exact(path.len())
                .map_err(Fault::Allocation)?;
            copy.extend_from_slice(path);
            Source::Path(copy)
        } else {
            Source::Script(u32::from(last as u16))
        };
        Ok(Self {
            conditions,
            calls,
            loops,
            states,
            line,
            instruction,
            source,
        })
    }

    pub(super) fn encode(&self, version: u32) -> Result<Vec<u8>, Fault> {
        let layout = Layout::of(version);
        let counts = [self.conditions.len(), self.calls.len(), self.loops.len()];
        if counts.into_iter().any(|count| count > layout.nest) {
            return Err(Fault::Invalid("saved task position nesting"));
        }
        let path = match &self.source {
            Source::Path(path) if layout.path => path.as_slice(),
            Source::Script(_) if !layout.path => &[],
            _ => return Err(Fault::Invalid("saved task position source")),
        };
        let length = 42 + 18 * counts[0] + 20 * counts[1] + 34 * counts[2];
        let length = length
            .checked_add(path.len())
            .ok_or(Fault::Invalid("saved task position length"))?;
        let mut out = Vec::new();
        out.try_reserve_exact(length).map_err(Fault::Allocation)?;
        out.extend(MAGIC);
        number(&mut out, self.conditions.len() as u32, 2);
        for record in &self.conditions {
            number(&mut out, u32::from(record.state), 2);
            number(&mut out, record.start, 8);
            number(&mut out, record.end, 8);
        }
        if layout.states {
            number(&mut out, u32::from(self.states[0]), 2);
        }
        number(&mut out, self.calls.len() as u32, 2);
        for record in &self.calls {
            number(&mut out, u32::from(record.if_depth), 2);
            number(&mut out, u32::from(record.loop_depth), 2);
            number(&mut out, record.instruction, 8);
            number(&mut out, u32::from(record.script as u16), 8);
        }
        number(&mut out, self.loops.len() as u32, 2);
        for record in &self.loops {
            number(&mut out, u32::from(record.state), 2);
            number(&mut out, record.start, 8);
            number(&mut out, record.end, 8);
            number(&mut out, record.iteration as u32, 8);
            number(&mut out, record.count as u32, 8);
        }
        if layout.states {
            number(&mut out, u32::from(self.states[1]), 2);
        }
        number(&mut out, self.line, 8);
        number(&mut out, self.instruction, 8);
        match self.source {
            Source::Script(script) => number(&mut out, u32::from(script as u16), 8),
            Source::Path(_) => {
                let length = u32::try_from(path.len())
                    .map_err(|_| Fault::Invalid("saved task position path length"))?;
                number(&mut out, length, 8);
                out.extend_from_slice(path);
            }
        }
        Ok(out)
    }
}

fn number(out: &mut Vec<u8>, value: u32, digits: u32) {
    for shift in (0..digits).rev() {
        out.push(b'a' + ((value >> (4 * shift)) & 15) as u8);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], Fault> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or(Fault::Invalid("saved task position length"))?;
        let out = self
            .bytes
            .get(self.offset..end)
            .ok_or(Fault::Invalid("truncated saved task position"))?;
        self.offset = end;
        Ok(out)
    }

    fn number(&mut self, digits: usize) -> Result<u32, Fault> {
        let mut value = 0;
        for &byte in self.take(digits)? {
            if !(b'a'..=b'p').contains(&byte) {
                return Err(Fault::Invalid("saved task position nibble"));
            }
            value = (value << 4) | u32::from(byte - b'a');
        }
        Ok(value)
    }

    fn byte(&mut self) -> Result<u8, Fault> {
        self.number(2).map(|n| n as u8)
    }

    fn word(&mut self) -> Result<u32, Fault> {
        self.number(8)
    }

    fn records<T>(
        &mut self,
        limit: usize,
        mut record: impl FnMut(&mut Self) -> Result<T, Fault>,
    ) -> Result<Vec<T>, Fault> {
        let count = usize::from(self.byte()?);
        if count > limit {
            return Err(Fault::Invalid("saved task position nesting"));
        }
        let mut records = Vec::new();
        records
            .try_reserve_exact(count)
            .map_err(Fault::Allocation)?;
        for _ in 0..count {
            records.push(record(self)?);
        }
        Ok(records)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERSIONS: [u32; 5] = [247, 290, 500, 481, 555];

    fn empty(version: u32) -> Position {
        Position {
            conditions: Vec::new(),
            calls: Vec::new(),
            loops: Vec::new(),
            states: [0; 2],
            line: 0,
            instruction: 0,
            source: if version == 247 {
                Source::Script(0)
            } else {
                Source::Path(Vec::new())
            },
        }
    }

    fn full(version: u32) -> Position {
        Position {
            conditions: vec![IfRecord {
                state: 11,
                start: 0x1234_5678,
                end: 0x9abc_def0,
            }],
            calls: vec![CallRecord {
                if_depth: 3,
                loop_depth: 2,
                instruction: 31,
                script: 0xabcd,
            }],
            loops: vec![LoopRecord {
                state: 15,
                start: 23,
                end: 0x1000_0002,
                count: -3,
                iteration: 5,
            }],
            states: if matches!(version, 247 | 290 | 500) {
                [7, 6]
            } else {
                [0; 2]
            },
            line: 0x1234_5678,
            instruction: 18,
            source: if version == 247 {
                Source::Script(0xabcd)
            } else {
                Source::Path(b"a/\x82\xa0".to_vec())
            },
        }
    }

    #[test]
    fn every_version_writes_its_own_envelope() {
        // Hand-written: counts, records, optional state bytes, tail.
        let conditions = b"abalbcdefghijklmnopa".as_slice();
        let calls = b"abadacaaaaaabpaaaaklmn".as_slice();
        let loops = b"abapaaaaaabhbaaaaaacaaaaaaafpppppppn".as_slice();
        let tail = b"bcdefghiaaaaaabc".as_slice();
        for version in VERSIONS {
            let (first, second) = match version {
                247 | 290 | 500 => (b"ah".as_slice(), b"ag".as_slice()),
                _ => (b"".as_slice(), b"".as_slice()),
            };
            let source = if version == 247 {
                b"aaaaklmn".as_slice()
            } else {
                b"aaaaaaaea/\x82\xa0"
            };
            let bytes = [
                &MAGIC, conditions, first, calls, loops, second, tail, source,
            ]
            .concat();
            let position = full(version);
            assert_eq!(position.encode(version).unwrap(), bytes, "{version}");
            assert_eq!(Position::parse(version, &bytes).unwrap(), position);
            for end in 0..bytes.len() {
                let result = Position::parse(version, &bytes[..end]);
                assert!(result.is_err(), "{version} length {end}");
            }
            let longer = [bytes.as_slice(), b"tail"].concat();
            assert_eq!(Position::parse(version, &longer).unwrap(), position);
        }
    }

    #[test]
    fn numbers_keep_their_stored_width() {
        for version in VERSIONS {
            let mut position = full(version);
            position.calls[0].script = 0x1234_abcd;
            position.loops[0].count = 0x1_ffff_fffd;
            position.loops[0].iteration = 0x2_8000_0001;
            let mut bytes = position.encode(version).unwrap();
            position.calls[0].script = 0xabcd;
            position.loops[0].count = -3;
            position.loops[0].iteration = -2_147_483_647;
            assert_eq!(Position::parse(version, &bytes).unwrap(), position);
            // Readers keep 16 bits of the script number as well.
            let state = if matches!(version, 247 | 290 | 500) {
                2
            } else {
                0
            };
            let at = 8 + 20 + state + 2 + 12;
            assert_eq!(&bytes[at..at + 8], b"aaaaklmn");
            bytes[at..at + 4].copy_from_slice(b"bcde");
            assert_eq!(Position::parse(version, &bytes).unwrap(), position);
            if version == 247 {
                let at = bytes.len() - 8;
                bytes[at..at + 4].copy_from_slice(b"bcde");
                assert_eq!(Position::parse(version, &bytes).unwrap(), position);
                position.source = Source::Script(0x1234_abcd);
                assert!(position.encode(version).unwrap().ends_with(b"aaaaklmn"));
            }
        }
    }

    #[test]
    fn the_reader_clamps_the_path_and_rejects_a_negative_length() {
        for version in [290, 500, 481, 555] {
            let mut position = empty(version);
            position.source = Source::Path(vec![b'x'; 263]);
            let mut bytes = position.encode(version).unwrap();
            position.source = Source::Path(vec![b'x'; 262]);
            assert_eq!(Position::parse(version, &bytes).unwrap(), position);
            let at = bytes.len() - 263 - 8;
            assert_eq!(&bytes[at..at + 8], b"aaaaabah");
            bytes[at..at + 8].copy_from_slice(b"hppppppp");
            assert_eq!(Position::parse(version, &bytes).unwrap(), position);
            bytes[at..at + 8].copy_from_slice(b"iaaaaaaa");
            assert!(Position::parse(version, &bytes).is_err(), "{version}");
        }
    }

    #[test]
    fn the_source_must_match_the_version() {
        for version in VERSIONS {
            let other = if version == 247 { 555 } else { 247 };
            let mut position = empty(version);
            position.source = empty(other).source;
            assert!(position.encode(version).is_err(), "{version}");
        }
    }

    #[test]
    fn malformed_positions_are_rejected() {
        for version in VERSIONS {
            let bytes = empty(version).encode(version).unwrap();
            for (at, value) in [(0, 9), (7, 9), (8, b'`'), (8, b'q'), (8, b'e'), (9, b'b')] {
                let mut invalid = bytes.clone();
                invalid[at] = value;
                let result = Position::parse(version, &invalid);
                assert!(result.is_err(), "{version} byte {at}: {value}");
            }
        }
    }

    #[test]
    fn each_stack_has_the_limit_of_its_version() {
        for version in VERSIONS {
            let limit = if matches!(version, 247 | 290) { 16 } else { 64 };
            let record = full(version);
            for stack in 0..3 {
                for (count, accepted) in [(limit, true), (limit + 1, false)] {
                    let mut position = empty(version);
                    match stack {
                        0 => position.conditions = vec![record.conditions[0].clone(); count],
                        1 => position.calls = vec![record.calls[0].clone(); count],
                        _ => position.loops = vec![record.loops[0].clone(); count],
                    }
                    let encoded = position.encode(version);
                    assert_eq!(encoded.is_ok(), accepted, "{version} {stack} {count}");
                    if let Ok(bytes) = encoded {
                        assert_eq!(Position::parse(version, &bytes).unwrap(), position);
                        // One more record in the count byte.
                        let state = usize::from(matches!(version, 247 | 290 | 500));
                        let at = [8, 10 + 2 * state, 12 + 2 * state][stack];
                        let mut invalid = bytes;
                        let wrong = [b'a' + ((limit + 1) >> 4) as u8, b'b'];
                        invalid[at..at + 2].copy_from_slice(&wrong);
                        invalid.resize(invalid.len() + 64, b'a');
                        assert!(matches!(
                            Position::parse(version, &invalid),
                            Err(Fault::Invalid("saved task position nesting"))
                        ));
                    }
                }
            }
        }
    }
}
