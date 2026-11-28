use std::ops::Range;

use super::{Commands, Error, Kind, Reader, profile::ScriptLayout};

const HEADER_SIZE: usize = 32;
const INSTRUCTION_SIZE: u32 = 4;
const ARGUMENT_SIZE: u32 = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScriptHeader {
    layout: ScriptLayout,
    pub version: u32,
    pub instruction_count: Option<u32>,
    pub instruction_bytes: u32,
    pub argument_bytes: u32,
    pub resource_bytes: u32,
    pub line_bytes: u32,
    pub reserved: u32,
}

impl ScriptHeader {
    pub fn read(bytes: &[u8]) -> Result<Self, Error> {
        let (mut reader, file, profile) = Reader::file(bytes, Kind::Script)?;
        let (
            instruction_count,
            instruction_bytes,
            argument_bytes,
            resource_bytes,
            line_bytes,
            reserved,
        ) = match profile.script {
            ScriptLayout::Split => {
                let count = reader.u32()?;
                let instructions = reader.u32()?;
                let arguments = reader.u32()?;
                let resources = reader.u32()?;
                let lines = reader.u32()?;
                let reserved = reader.u32()?;
                if count.checked_mul(INSTRUCTION_SIZE) != Some(instructions)
                    || lines != instructions
                {
                    return Err(reader.invalid(
                        "instruction and line sections must have four bytes per instruction",
                    ));
                }
                if !arguments.is_multiple_of(ARGUMENT_SIZE) {
                    return Err(reader.invalid("argument section has a partial descriptor"));
                }
                (
                    Some(count),
                    instructions,
                    arguments,
                    resources,
                    lines,
                    reserved,
                )
            }
            ScriptLayout::Inline { .. } => {
                let instructions = reader.u32()?;
                let resources = reader.u32()?;
                let resources_start = reader.u32()?;
                let reserved = reader.u32()?;
                reader.take(8)?;
                if u64::from(resources_start) != HEADER_SIZE as u64 + u64::from(instructions) {
                    return Err(reader
                        .invalid("resource offset does not follow the inline command section"));
                }
                (None, instructions, 0, resources, 0, reserved)
            }
        };
        let header = Self {
            layout: profile.script,
            version: file.version,
            instruction_count,
            instruction_bytes,
            argument_bytes,
            resource_bytes,
            line_bytes,
            reserved,
        };
        for size in header.section_sizes() {
            reader.take(size as usize)?;
        }
        reader.finish()?;
        Ok(header)
    }

    /// Recover the build's XOR key from a zero first resource offset.
    /// The key must also make the instruction argument counts add up to the
    /// descriptor count. The caller can supply a key directly for files
    /// without that invariant. Inline (247 and 290) scripts always give
    /// `None` here: their key needs the command table, so `Script::read`
    /// recovers it.
    pub fn derive_key(bytes: &[u8]) -> Result<Option<u32>, Error> {
        let header = Self::read(bytes)?;
        header.split_key(bytes)
    }

    fn split_key(self, bytes: &[u8]) -> Result<Option<u32>, Error> {
        if self.argument_bytes == 0 {
            return Ok(None);
        }
        let mut reader = Reader::new(bytes);
        reader.take(HEADER_SIZE)?;
        let code = reader.take(self.instruction_bytes as usize)?;
        let descriptors = reader.offset;
        reader.take(8)?;
        let key = reader.u32()?;
        let count_mask = key.to_le_bytes()[1];
        let arguments: u64 = code
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[_, count, _, _]| u64::from(count ^ count_mask))
            .sum();
        if arguments * u64::from(ARGUMENT_SIZE) != u64::from(self.argument_bytes) {
            return Err(Error::Invalid {
                offset: descriptors,
                reason: "derived key does not match the instruction argument counts",
            });
        }
        Ok(Some(key))
    }

    pub fn is_inline(self) -> bool {
        matches!(self.layout, ScriptLayout::Inline { .. })
    }

    pub fn resource_offset(self) -> u64 {
        HEADER_SIZE as u64 + u64::from(self.instruction_bytes) + u64::from(self.argument_bytes)
    }

    fn byte_offset(self, address: u32) -> u64 {
        let unit = if self.is_inline() {
            1
        } else {
            u64::from(INSTRUCTION_SIZE)
        };
        HEADER_SIZE as u64 + u64::from(address) * unit
    }

    fn section_sizes(self) -> [u32; 4] {
        [
            self.instruction_bytes,
            self.argument_bytes,
            self.resource_bytes,
            self.line_bytes,
        ]
    }

    fn ranges(self) -> [Range<usize>; 4] {
        // Call after read has checked the combined extent.
        let mut start = HEADER_SIZE;
        self.section_sizes().map(|size| {
            let end = start + size as usize;
            let range = start..end;
            start = end;
            range
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArgumentKind {
    Text,
    Expression,
    Branch,
    Descriptor,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Argument {
    pub id: u16,
    pub value_type: u8,
    pub assignment: u8,
    pub size: u32,
    pub offset: u32,
    pub kind: ArgumentKind,
}

impl Argument {
    fn read(reader: &mut Reader<'_>, command: &[u8], header: ScriptHeader) -> Result<Self, Error> {
        let start = reader.offset;
        let invalid = |reason| Error::Invalid {
            offset: start,
            reason,
        };
        let id = reader.u16()?;
        let value_type = reader.u8()?;
        let assignment = reader.u8()?;
        let (size, offset) = match (header.layout, command) {
            (ScriptLayout::Inline { return_word }, b"RETURNCODE") => {
                // The record has no resource offset, so it cannot hold a value.
                if value_type != 0 {
                    return Err(invalid("inline RETURNCODE argument has a value type"));
                }
                (if return_word { reader.u32()? } else { 0 }, 0)
            }
            _ => (reader.u32()?, reader.u32()?),
        };
        // YSCM gives these commands no argument types, so the command decides
        // what a type-0 descriptor holds. Every other type-0 descriptor seen
        // so far, including S_INT and S_STR declarations, is an expression.
        let kind = match (value_type, command) {
            (0, b"WORD") => ArgumentKind::Text,
            (0, b"IF" | b"ELSE" | b"LOOP") => ArgumentKind::Branch,
            (0, b"RETURNCODE") => ArgumentKind::Descriptor,
            _ => ArgumentKind::Expression,
        };
        match kind {
            ArgumentKind::Text | ArgumentKind::Expression => {
                if offset
                    .checked_add(size)
                    .is_none_or(|end| end > header.resource_bytes)
                {
                    return Err(invalid("argument slice lies outside the resource section"));
                }
            }
            ArgumentKind::Branch => {
                let end = header.instruction_count.unwrap_or(header.instruction_bytes);
                if size > end || offset > header.resource_bytes {
                    return Err(invalid("branch target lies outside the script"));
                }
            }
            ArgumentKind::Descriptor => {}
        }
        Ok(Self {
            id,
            value_type,
            assignment,
            size,
            offset,
            kind,
        })
    }

    /// Destination instruction index of a branch descriptor.
    /// IF and ELSE store size 0 when the branch has no destination, and no
    /// branch can target instruction 0 because every target follows its
    /// branching instruction.
    pub fn branch_target(&self) -> Option<u32> {
        (self.kind == ArgumentKind::Branch && self.size != 0).then_some(self.size)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Instruction {
    pub index: u32,
    pub offset: u64,
    pub opcode: u8,
    pub extra: u16,
    pub line: u32,
    arguments: Range<usize>,
}

/// Decoded instructions and sections with the XOR removed.
#[derive(Debug)]
pub struct Script {
    pub header: ScriptHeader,
    pub key: Option<u32>,
    bytes: Vec<u8>,
    sections: [Range<usize>; 4],
    instructions: Vec<Instruction>,
    arguments: Vec<Argument>,
}

impl Script {
    /// An explicit key takes precedence over the known-zero resource offset.
    /// A nonempty script with no arguments needs a key from its build.
    pub fn read(
        mut bytes: Vec<u8>,
        commands: &Commands<'_>,
        key: Option<u32>,
    ) -> Result<Self, Error> {
        let header = ScriptHeader::read(&bytes)?;
        let key = match key {
            Some(_) => key,
            None if header.is_inline() => inline_key(&bytes, header, commands),
            None => header.split_key(&bytes)?,
        };
        if key.is_none() && (header.instruction_bytes != 0 || header.resource_bytes != 0) {
            return Err(Error::MissingKey);
        }
        let sections = header.ranges();
        if let Some(key) = key {
            let key = key.to_le_bytes();
            for section in &sections {
                for (byte, mask) in bytes[section.clone()].iter_mut().zip(key.iter().cycle()) {
                    *byte ^= mask;
                }
            }
        }

        let mut instructions = Vec::new();
        let mut arguments = Vec::new();
        let reader = |index: usize| Reader {
            offset: sections[index].start,
            remaining: &bytes[sections[index].clone()],
        };
        let mut code = reader(0);
        let mut descriptors = reader(1);
        let mut lines = reader(3);
        while !code.remaining.is_empty() {
            let offset = code.offset as u64;
            let opcode = code.u8()?;
            let arg_count = code.u8()?;
            let (extra, line) = if header.is_inline() {
                (0, code.u32()?)
            } else {
                (code.u16()?, lines.u32()?)
            };
            let command = commands.get(opcode).ok_or(Error::Invalid {
                offset: offset as usize,
                reason: "opcode has no YSCM command",
            })?;

            let first = arguments.len();
            let descriptor_reader = if header.is_inline() {
                &mut code
            } else {
                &mut descriptors
            };
            for _ in 0..arg_count {
                let argument = Argument::read(descriptor_reader, command.name, header)?;
                arguments.try_reserve(1)?;
                arguments.push(argument);
            }
            instructions.try_reserve(1)?;
            instructions.push(Instruction {
                index: instructions.len() as u32,
                offset,
                opcode,
                extra,
                line,
                arguments: first..arguments.len(),
            });
        }
        descriptors.finish()?;
        if header.is_inline() {
            // Inline targets are byte addresses, so check they start a record.
            for instruction in &instructions {
                for argument in &arguments[instruction.arguments.clone()] {
                    let Some(target) = argument.branch_target() else {
                        continue;
                    };
                    let address = HEADER_SIZE as u64 + u64::from(target);
                    if target != header.instruction_bytes
                        && instructions
                            .binary_search_by_key(&address, |other| other.offset)
                            .is_err()
                    {
                        return Err(Error::Invalid {
                            offset: instruction.offset as usize,
                            reason: "branch target is not an instruction start",
                        });
                    }
                }
            }
        }
        Ok(Self {
            header,
            key,
            bytes,
            sections,
            instructions,
            arguments,
        })
    }

    pub fn sections(&self) -> [&[u8]; 4] {
        std::array::from_fn(|i| &self.bytes[self.sections[i].clone()])
    }

    pub fn instructions(&self) -> &[Instruction] {
        &self.instructions
    }

    pub fn instruction_address(&self, instruction: &Instruction) -> u32 {
        if self.header.is_inline() {
            instruction.offset.saturating_sub(HEADER_SIZE as u64) as u32
        } else {
            instruction.index
        }
    }

    pub(crate) fn index_at_address(&self, address: u32) -> Option<usize> {
        if self.header.is_inline() {
            return self
                .instructions
                .binary_search_by_key(&address, |inst| self.instruction_address(inst))
                .ok();
        }
        let index = usize::try_from(address).ok()?;
        (index < self.instructions.len()).then_some(index)
    }

    pub fn branch_byte_offset(&self, address: u32) -> u64 {
        self.header.byte_offset(address)
    }

    pub fn arguments(&self, instruction: &Instruction) -> &[Argument] {
        self.arguments
            .get(instruction.arguments.clone())
            .unwrap_or_default()
    }

    pub fn argument_bytes(&self, argument: &Argument) -> Option<&[u8]> {
        if matches!(argument.kind, ArgumentKind::Text | ArgumentKind::Expression) {
            let start = argument.offset as usize;
            let end = start.checked_add(argument.size as usize)?;
            self.bytes[self.sections[2].clone()].get(start..end)
        } else {
            None
        }
    }
}

fn inline_key(bytes: &[u8], header: ScriptHeader, commands: &Commands<'_>) -> Option<u32> {
    if header.instruction_bytes < 18 || header.resource_bytes == 0 {
        return None;
    }
    let code = bytes.get(HEADER_SIZE..HEADER_SIZE + 18)?;
    // The offset of the first inline descriptor starts at byte 14 of the
    // section, two lanes into the key. Assume a zero resource offset and
    // require a first command with a full resource descriptor.
    let [_, _, _, _, _, _, _, _, _, _, a, b, c, d, e, f, g, h] = *code.first_chunk()?;
    let key = u32::from_le_bytes([e, f, g, h]).rotate_left(16);
    let [k0, k1, k2, k3] = key.to_le_bytes();
    let command = commands.get(code[0] ^ k0)?;
    if code[1] ^ k1 == 0
        || command.name == b"RETURNCODE"
        || u32::from_le_bytes([a ^ k2, b ^ k3, c ^ k0, d ^ k1]) > header.resource_bytes
    {
        return None;
    }
    Some(key)
}
