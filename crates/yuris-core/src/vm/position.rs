use super::Fault;

const MAGIC: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
const NEST_LIMIT: usize = 64;
const FOUR_LEAF_NEST_LIMIT: usize = 16;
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Position {
    pub(super) conditions: Vec<IfRecord>,
    pub(super) calls: Vec<CallRecord>,
    pub(super) loops: Vec<LoopRecord>,
    pub(super) text_line: u32,
    pub(super) instruction: u32,
    pub(super) script_path: Vec<u8>,
}

impl Position {
    /// Returns the number of bytes consumed, as the native reader does.
    pub(super) fn parse(bytes: &[u8]) -> Result<(Self, usize), Fault> {
        let mut input = Reader { bytes, offset: 0 };
        if input.take(MAGIC.len())? != MAGIC {
            return Err(Fault::Invalid("saved task position signature"));
        }
        let mut conditions = Vec::new();
        let count = input.count()?;
        conditions
            .try_reserve_exact(count)
            .map_err(Fault::Allocation)?;
        for _ in 0..count {
            conditions.push(IfRecord {
                state: input.byte()?,
                start: input.word()?,
                end: input.word()?,
            });
        }
        let mut calls = Vec::new();
        let count = input.count()?;
        calls.try_reserve_exact(count).map_err(Fault::Allocation)?;
        for _ in 0..count {
            calls.push(CallRecord {
                if_depth: input.byte()?,
                loop_depth: input.byte()?,
                instruction: input.word()?,
                script: u32::from(input.word()? as u16),
            });
        }
        let mut loops = Vec::new();
        let count = input.count()?;
        loops.try_reserve_exact(count).map_err(Fault::Allocation)?;
        for _ in 0..count {
            loops.push(LoopRecord {
                state: input.byte()?,
                start: input.word()?,
                end: input.word()?,
                iteration: i64::from(input.word()? as i32),
                count: i64::from(input.word()? as i32),
            });
        }
        let text_line = input.word()?;
        let instruction = input.word()?;
        // Erewhon 0x453015 and Drapri's corresponding reader clamp before
        // copying the path, and advance only by the clamped byte count.
        let path_len = input.word()?;
        if path_len > i32::MAX as u32 {
            return Err(Fault::Invalid("saved task position path length"));
        }
        let path_len = (path_len as usize).min(PATH_READ_LIMIT);
        let path = input.take(path_len)?;
        let mut script_path = Vec::new();
        script_path
            .try_reserve_exact(path_len)
            .map_err(Fault::Allocation)?;
        script_path.extend_from_slice(path);
        Ok((
            Self {
                conditions,
                calls,
                loops,
                text_line,
                instruction,
                script_path,
            },
            input.offset,
        ))
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>, Fault> {
        if [self.conditions.len(), self.calls.len(), self.loops.len()]
            .into_iter()
            .any(|count| count > NEST_LIMIT)
        {
            return Err(Fault::Invalid("saved task position nesting"));
        }
        let path_len = u32::try_from(self.script_path.len())
            .map_err(|_| Fault::Invalid("saved task position path length"))?;
        let length = 38usize
            .checked_add(18 * self.conditions.len())
            .and_then(|n| n.checked_add(20 * self.calls.len()))
            .and_then(|n| n.checked_add(34 * self.loops.len()))
            .and_then(|n| n.checked_add(self.script_path.len()))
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
        number(&mut out, self.text_line, 8);
        number(&mut out, self.instruction, 8);
        number(&mut out, path_len, 8);
        out.extend_from_slice(&self.script_path);
        Ok(out)
    }
}

/// Four-leaf 247 has a separate fixed-array task layout and saves byte
/// addresses and a file number instead of the modern text line and path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct FourLeafPosition {
    pub(super) conditions: Vec<IfRecord>,
    /// Native task +0xa4; its role is not yet established.
    pub(super) native_a4: u8,
    pub(super) calls: Vec<CallRecord>,
    pub(super) loops: Vec<LoopRecord>,
    /// Native task +0x2c0; its role is not yet established.
    pub(super) native_2c0: u8,
    pub(super) source_line: u32,
    /// Cursor relative to the inline instruction section, after operands.
    pub(super) instruction: u32,
    pub(super) script: u32,
}

impl FourLeafPosition {
    pub(super) fn parse(bytes: &[u8]) -> Result<(Self, usize), Fault> {
        let mut input = Reader { bytes, offset: 0 };
        if input.take(MAGIC.len())? != MAGIC {
            return Err(Fault::Invalid("saved task position signature"));
        }
        let mut conditions = Vec::new();
        let count = input.count_with_limit(FOUR_LEAF_NEST_LIMIT)?;
        conditions
            .try_reserve_exact(count)
            .map_err(Fault::Allocation)?;
        for _ in 0..count {
            conditions.push(IfRecord {
                state: input.byte()?,
                start: input.word()?,
                end: input.word()?,
            });
        }
        let native_a4 = input.byte()?;
        let mut calls = Vec::new();
        let count = input.count_with_limit(FOUR_LEAF_NEST_LIMIT)?;
        calls.try_reserve_exact(count).map_err(Fault::Allocation)?;
        for _ in 0..count {
            calls.push(CallRecord {
                if_depth: input.byte()?,
                loop_depth: input.byte()?,
                instruction: input.word()?,
                script: u32::from(input.word()? as u16),
            });
        }
        let mut loops = Vec::new();
        let count = input.count_with_limit(FOUR_LEAF_NEST_LIMIT)?;
        loops.try_reserve_exact(count).map_err(Fault::Allocation)?;
        for _ in 0..count {
            loops.push(LoopRecord {
                state: input.byte()?,
                start: input.word()?,
                end: input.word()?,
                iteration: i64::from(input.word()? as i32),
                count: i64::from(input.word()? as i32),
            });
        }
        let native_2c0 = input.byte()?;
        let source_line = input.word()?;
        let instruction = input.word()?;
        let script = u32::from(input.word()? as u16);
        Ok((
            Self {
                conditions,
                native_a4,
                calls,
                loops,
                native_2c0,
                source_line,
                instruction,
                script,
            },
            input.offset,
        ))
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>, Fault> {
        if [self.conditions.len(), self.calls.len(), self.loops.len()]
            .into_iter()
            .any(|count| count > FOUR_LEAF_NEST_LIMIT)
        {
            return Err(Fault::Invalid("saved task position nesting"));
        }
        let length =
            42 + 18 * self.conditions.len() + 20 * self.calls.len() + 34 * self.loops.len();
        let mut out = Vec::new();
        out.try_reserve_exact(length).map_err(Fault::Allocation)?;
        out.extend(MAGIC);
        number(&mut out, self.conditions.len() as u32, 2);
        for record in &self.conditions {
            number(&mut out, u32::from(record.state), 2);
            number(&mut out, record.start, 8);
            number(&mut out, record.end, 8);
        }
        number(&mut out, u32::from(self.native_a4), 2);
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
        number(&mut out, u32::from(self.native_2c0), 2);
        number(&mut out, self.source_line, 8);
        number(&mut out, self.instruction, 8);
        number(&mut out, u32::from(self.script as u16), 8);
        Ok(out)
    }
}

/// These releases retain the two array-layout state bytes but save a path.
/// `line` is the source line in 290 and TEXTLINE in 500.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ArrayPosition<const NEST: usize> {
    pub(super) conditions: Vec<IfRecord>,
    pub(super) call_state: u8,
    pub(super) calls: Vec<CallRecord>,
    pub(super) loops: Vec<LoopRecord>,
    pub(super) local_state: u8,
    pub(super) line: u32,
    pub(super) instruction: u32,
    pub(super) script_path: Vec<u8>,
}

pub(super) type ErogePosition = ArrayPosition<16>;
pub(super) type EuphoriaPosition = ArrayPosition<64>;

impl<const NEST: usize> ArrayPosition<NEST> {
    pub(super) fn parse(bytes: &[u8]) -> Result<(Self, usize), Fault> {
        let mut input = Reader { bytes, offset: 0 };
        if input.take(MAGIC.len())? != MAGIC {
            return Err(Fault::Invalid("saved task position signature"));
        }
        let mut conditions = Vec::new();
        let count = input.count_with_limit(NEST)?;
        conditions
            .try_reserve_exact(count)
            .map_err(Fault::Allocation)?;
        for _ in 0..count {
            conditions.push(IfRecord {
                state: input.byte()?,
                start: input.word()?,
                end: input.word()?,
            });
        }
        let call_state = input.byte()?;
        let mut calls = Vec::new();
        let count = input.count_with_limit(NEST)?;
        calls.try_reserve_exact(count).map_err(Fault::Allocation)?;
        for _ in 0..count {
            calls.push(CallRecord {
                if_depth: input.byte()?,
                loop_depth: input.byte()?,
                instruction: input.word()?,
                script: u32::from(input.word()? as u16),
            });
        }
        let mut loops = Vec::new();
        let count = input.count_with_limit(NEST)?;
        loops.try_reserve_exact(count).map_err(Fault::Allocation)?;
        for _ in 0..count {
            loops.push(LoopRecord {
                state: input.byte()?,
                start: input.word()?,
                end: input.word()?,
                iteration: i64::from(input.word()? as i32),
                count: i64::from(input.word()? as i32),
            });
        }
        let local_state = input.byte()?;
        let line = input.word()?;
        let instruction = input.word()?;
        let path_len = input.word()?;
        if path_len > i32::MAX as u32 {
            return Err(Fault::Invalid("saved task position path length"));
        }
        // Both native readers clamp their path copy to 262 bytes.
        let path_len = (path_len as usize).min(PATH_READ_LIMIT);
        let prefix_len = input.offset;
        let path = input.take(path_len)?;
        let mut script_path = Vec::new();
        script_path
            .try_reserve_exact(path_len)
            .map_err(Fault::Allocation)?;
        script_path.extend_from_slice(path);
        // Eroge 0x437cdf returns only the prefix length: its reader never
        // adds the copied path length to EBX. Euphoria 0x44021e does.
        let reported = if NEST == 16 { prefix_len } else { input.offset };
        Ok((
            Self {
                conditions,
                call_state,
                calls,
                loops,
                local_state,
                line,
                instruction,
                script_path,
            },
            reported,
        ))
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>, Fault> {
        if [self.conditions.len(), self.calls.len(), self.loops.len()]
            .into_iter()
            .any(|count| count > NEST || count > u8::MAX as usize)
        {
            return Err(Fault::Invalid("saved task position nesting"));
        }
        let path_len = u32::try_from(self.script_path.len())
            .map_err(|_| Fault::Invalid("saved task position path length"))?;
        let length = 42usize
            .checked_add(18 * self.conditions.len())
            .and_then(|n| n.checked_add(20 * self.calls.len()))
            .and_then(|n| n.checked_add(34 * self.loops.len()))
            .and_then(|n| n.checked_add(self.script_path.len()))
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
        number(&mut out, u32::from(self.call_state), 2);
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
        number(&mut out, u32::from(self.local_state), 2);
        number(&mut out, self.line, 8);
        number(&mut out, self.instruction, 8);
        number(&mut out, path_len, 8);
        out.extend_from_slice(&self.script_path);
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

    fn count(&mut self) -> Result<usize, Fault> {
        self.count_with_limit(NEST_LIMIT)
    }

    fn count_with_limit(&mut self, limit: usize) -> Result<usize, Fault> {
        let count = usize::from(self.byte()?);
        if count > limit {
            return Err(Fault::Invalid("saved task position nesting"));
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_stacks_have_the_native_magic_and_high_nibble_first_words() {
        let position = Position {
            text_line: 0x1234_5678,
            instruction: 0x9abc_def0,
            script_path: b"a/\x82\xa0".to_vec(),
            ..Position::default()
        };
        // Counts: aa, aa, aa. Words: 12345678, 9abcdef0, 00000004.
        // Keep the fixture as explicit byte groups to expose field boundaries.
        let explicit = [
            MAGIC.as_slice(),
            b"aa",
            b"aa",
            b"aa",
            b"bcdefghi",
            b"jklmnopa",
            b"aaaaaaae",
            b"a/\x82\xa0",
        ]
        .concat();
        assert_eq!(position.encode().unwrap(), explicit);
        assert_eq!(
            Position::parse(&explicit).unwrap(),
            (position, explicit.len())
        );
    }

    #[test]
    fn each_native_stack_uses_its_own_record_shape() {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(b"ab");
        bytes.extend(b"albcdefghijklmnopa");
        bytes.extend(b"ab");
        bytes.extend(b"adacaaaaaabpaaaaklmn");
        bytes.extend(b"ab");
        bytes.extend(b"apaaaaaabhbaaaaaacaaaaaaafpppppppn");
        bytes.extend(b"aaaaaachaaaaaabcaaaaaaadxyz");
        let expected = Position {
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
            text_line: 39,
            instruction: 18,
            script_path: b"xyz".to_vec(),
        };
        assert_eq!(expected.encode().unwrap(), bytes);
        assert_eq!(Position::parse(&bytes).unwrap(), (expected, bytes.len()));
    }

    #[test]
    fn loop_values_keep_the_low_signed_word_and_call_script_is_a_word() {
        let mut position = Position {
            calls: vec![CallRecord {
                if_depth: 0,
                loop_depth: 0,
                instruction: 7,
                script: 0x1234_abcd,
            }],
            loops: vec![LoopRecord {
                state: 1,
                start: 3,
                end: 5,
                count: 0x1_ffff_fffd,
                iteration: 0x2_8000_0001,
            }],
            ..Position::default()
        };
        let bytes = position.encode().unwrap();
        position.calls[0].script = 0xabcd;
        position.loops[0].count = -3;
        position.loops[0].iteration = -2_147_483_647;
        assert_eq!(Position::parse(&bytes).unwrap(), (position, bytes.len()));
    }

    #[test]
    fn the_reader_clamps_path_bytes_and_leaves_trailing_data() {
        let position = Position {
            script_path: vec![b'x'; 263],
            ..Position::default()
        };
        let mut bytes = position.encode().unwrap();
        bytes.extend(b"tail");
        let (parsed, used) = Position::parse(&bytes).unwrap();
        assert_eq!(parsed.script_path, vec![b'x'; 262]);
        assert_eq!(used, 38 + 262);
        assert_eq!(&bytes[used..], b"xtail");
    }

    #[test]
    fn malformed_positions_return_errors_at_every_truncation() {
        let bytes = Position {
            script_path: b"abc".to_vec(),
            ..Position::default()
        }
        .encode()
        .unwrap();
        for end in 0..bytes.len() {
            assert!(Position::parse(&bytes[..end]).is_err(), "length {end}");
        }
        for (at, value) in [(0, 9), (8, b'`'), (8, b'q'), (8, b'e'), (9, b'b')] {
            let mut invalid = bytes.clone();
            invalid[at] = value;
            assert!(Position::parse(&invalid).is_err(), "byte {at}: {value}");
        }
        let mut invalid = bytes;
        invalid[30..38].copy_from_slice(b"iaaaaaaa");
        assert!(Position::parse(&invalid).is_err());
    }

    #[test]
    fn nesting_accepts_64_and_rejects_65() {
        let mut position = Position::default();
        let record = IfRecord {
            state: 1,
            start: 3,
            end: 7,
        };
        position.conditions = vec![record.clone(); 64];
        let bytes = position.encode().unwrap();
        assert_eq!(Position::parse(&bytes).unwrap().0, position);
        position.conditions.push(record);
        assert!(position.encode().is_err());
        let mut invalid = MAGIC.to_vec();
        invalid.extend(b"eb");
        assert!(Position::parse(&invalid).is_err());
    }

    #[test]
    fn four_leaf_saves_two_state_bytes_a_source_line_byte_pc_and_file_number() {
        let position = FourLeafPosition {
            native_a4: 11,
            native_2c0: 3,
            source_line: 0x1234_5678,
            instruction: 0x1234,
            script: 0xabcd,
            ..FourLeafPosition::default()
        };
        let bytes = [
            MAGIC.as_slice(),
            b"aa",
            b"al",
            b"aa",
            b"aa",
            b"ad",
            b"bcdefghi",
            b"aaaabcde",
            b"aaaaklmn",
        ]
        .concat();
        assert_eq!(bytes.len(), 42);
        assert_eq!(position.encode().unwrap(), bytes);
        assert_eq!(FourLeafPosition::parse(&bytes).unwrap(), (position, 42));
        for end in 0..bytes.len() {
            assert!(
                FourLeafPosition::parse(&bytes[..end]).is_err(),
                "length {end}"
            );
        }
    }

    #[test]
    fn four_leaf_keeps_the_stack_wire_order_and_16_entry_array_limit() {
        let position = FourLeafPosition {
            conditions: vec![IfRecord {
                state: 11,
                start: 0x1234_5678,
                end: 0x9abc_def0,
            }],
            native_a4: 7,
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
            native_2c0: 6,
            source_line: 39,
            instruction: 18,
            script: 9,
        };
        let mut bytes = MAGIC.to_vec();
        bytes.extend(b"abalbcdefghijklmnopa");
        bytes.extend(b"ahabadacaaaaaabpaaaaklmn");
        bytes.extend(b"abapaaaaaabhbaaaaaacaaaaaaafpppppppn");
        bytes.extend(b"agaaaaaachaaaaaabcaaaaaaaj");
        assert_eq!(position.encode().unwrap(), bytes);
        assert_eq!(
            FourLeafPosition::parse(&bytes).unwrap(),
            (position, bytes.len())
        );
        let mut position = FourLeafPosition {
            conditions: vec![
                IfRecord {
                    state: 0,
                    start: 3,
                    end: 7
                };
                16
            ],
            ..FourLeafPosition::default()
        };
        assert!(position.encode().is_ok());
        position.conditions.push(IfRecord {
            state: 0,
            start: 3,
            end: 7,
        });
        assert!(position.encode().is_err());
        let mut invalid = MAGIC.to_vec();
        invalid.extend(b"bb");
        assert!(FourLeafPosition::parse(&invalid).is_err());
    }

    #[test]
    fn array_path_envelope_keeps_both_state_bytes_before_the_line_and_raw_path() {
        let position = ErogePosition {
            call_state: 11,
            local_state: 3,
            line: 0x1234_5678,
            instruction: 0x9abc_def0,
            script_path: b"a/\x82\xa0".to_vec(),
            ..ErogePosition::default()
        };
        let bytes = [
            MAGIC.as_slice(),
            b"aa",
            b"al",
            b"aa",
            b"aa",
            b"ad",
            b"bcdefghi",
            b"jklmnopa",
            b"aaaaaaae",
            b"a/\x82\xa0",
        ]
        .concat();
        assert_eq!(bytes.len(), 46);
        assert_eq!(position.encode().unwrap(), bytes);
        assert_eq!(ErogePosition::parse(&bytes).unwrap(), (position, 42));
        let parsed = EuphoriaPosition::parse(&bytes).unwrap().0;
        assert_eq!(
            (parsed.call_state, parsed.local_state, parsed.line),
            (11, 3, 0x1234_5678)
        );
        for end in 0..bytes.len() {
            assert!(ErogePosition::parse(&bytes[..end]).is_err(), "length {end}");
        }
    }

    #[test]
    fn array_path_envelopes_use_their_release_nesting_limits() {
        let records = vec![
            IfRecord {
                state: 0,
                start: 3,
                end: 7
            };
            64
        ];
        let modern = EuphoriaPosition {
            conditions: records.clone(),
            ..EuphoriaPosition::default()
        };
        let bytes = modern.encode().unwrap();
        assert!(EuphoriaPosition::parse(&bytes).is_ok());
        assert!(ErogePosition::parse(&bytes).is_err());
        assert!(
            ErogePosition {
                conditions: records,
                ..ErogePosition::default()
            }
            .encode()
            .is_err()
        );
    }

    #[test]
    fn array_path_stack_fixture_is_independent_of_the_modern_envelope() {
        let position = ErogePosition {
            conditions: vec![IfRecord {
                state: 11,
                start: 0x1234_5678,
                end: 0x9abc_def0,
            }],
            call_state: 7,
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
            local_state: 6,
            line: 39,
            instruction: 18,
            script_path: b"a/\x82\xa0".to_vec(),
        };
        let mut bytes = MAGIC.to_vec();
        bytes.extend(b"abalbcdefghijklmnopa");
        bytes.extend(b"ahabadacaaaaaabpaaaaklmn");
        bytes.extend(b"abapaaaaaabhbaaaaaacaaaaaaafpppppppn");
        bytes.extend(b"agaaaaaachaaaaaabcaaaaaaaea/\x82\xa0");
        assert_eq!(bytes.len(), 118);
        assert_eq!(position.encode().unwrap(), bytes);
        assert_eq!(ErogePosition::parse(&bytes).unwrap(), (position, 114));
        assert_eq!(
            EuphoriaPosition::parse(&bytes).unwrap().0.encode().unwrap(),
            bytes
        );
    }

    #[test]
    fn array_path_readers_clamp_copy_but_report_different_native_lengths() {
        let mut bytes = EuphoriaPosition {
            script_path: vec![b'x'; 263],
            ..EuphoriaPosition::default()
        }
        .encode()
        .unwrap();
        bytes.extend(b"tail");
        let (parsed, used) = EuphoriaPosition::parse(&bytes).unwrap();
        assert_eq!(parsed.script_path.len(), 262);
        assert_eq!(used, 42 + 262);
        assert_eq!(&bytes[used..], b"xtail");
        let (parsed, used) = ErogePosition::parse(&bytes).unwrap();
        assert_eq!(parsed.script_path.len(), 262);
        assert_eq!(used, 42);
    }

    #[test]
    fn raw_modern_call_file_id_discards_high_16_bits() {
        // Native call.script is encoded as eight nibbles but restored to u16.
        // Supply 0x1234abcd directly; an encoder would discard 0x1234 first.
        let bytes = [
            b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
            b"aa", // IF count 0
            b"ab", // call count 1
            b"aa",
            b"aa",       // caller IF/LOOP depths 0
            b"aaaaaabp", // return instruction 31
            b"bcdeklmn", // native file word 0x1234abcd
            b"aa",       // LOOP count 0
            b"aaaaaach", // TEXTLINE 39
            b"aaaaaabc", // current instruction 18
            b"aaaaaaaa", // path length 0
        ]
        .concat();
        assert_eq!(bytes.len(), 58);
        let (position, used) = Position::parse(&bytes).unwrap();
        assert_eq!(used, 58);
        assert_eq!(
            position.calls,
            vec![CallRecord {
                if_depth: 0,
                loop_depth: 0,
                instruction: 31,
                script: 0xabcd,
            }]
        );
    }
}
