use std::ops::Range;

use super::{Commands, Error, Kind, Reader};

const HEADER_SIZE: usize = 32;
const INSTRUCTION_SIZE: u32 = 4;
const ARGUMENT_SIZE: u32 = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScriptHeader {
    pub instruction_count: u32,
    pub instruction_bytes: u32,
    pub argument_bytes: u32,
    pub resource_bytes: u32,
    pub line_bytes: u32,
    pub reserved: u32,
}

impl ScriptHeader {
    pub fn read(bytes: &[u8]) -> Result<Self, Error> {
        let mut reader = Reader::file(bytes, Kind::Script)?;
        let header = Self {
            instruction_count: reader.u32()?,
            instruction_bytes: reader.u32()?,
            argument_bytes: reader.u32()?,
            resource_bytes: reader.u32()?,
            line_bytes: reader.u32()?,
            reserved: reader.u32()?,
        };
        if header.instruction_count.checked_mul(INSTRUCTION_SIZE) != Some(header.instruction_bytes)
            || header.line_bytes != header.instruction_bytes
        {
            return Err(reader
                .invalid("instruction and line sections must have four bytes per instruction"));
        }
        if !header.argument_bytes.is_multiple_of(ARGUMENT_SIZE) {
            return Err(reader.invalid("argument section has a partial descriptor"));
        }
        for size in header.section_sizes() {
            reader.take(size as usize)?;
        }
        reader.finish()?;
        Ok(header)
    }

    /// Recover the build's XOR key from a zero first resource offset.
    /// The key must also make the instruction argument counts add up to the
    /// descriptor count. The caller can supply a key directly for files
    /// without that invariant.
    pub fn derive_key(bytes: &[u8]) -> Result<Option<u32>, Error> {
        let header = Self::read(bytes)?;
        if header.argument_bytes == 0 {
            return Ok(None);
        }
        let mut reader = Reader::new(bytes);
        reader.take(HEADER_SIZE)?;
        let code = reader.take(header.instruction_bytes as usize)?;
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
        if arguments * u64::from(ARGUMENT_SIZE) != u64::from(header.argument_bytes) {
            return Err(Error::Invalid {
                offset: descriptors,
                reason: "derived key does not match the instruction argument counts",
            });
        }
        Ok(Some(key))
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
        let size = reader.u32()?;
        let offset = reader.u32()?;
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
                if size > header.instruction_count || offset > header.resource_bytes {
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

/// Decoded instructions plus the original four sections with the XOR removed.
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
            None => ScriptHeader::derive_key(&bytes)?,
        };
        if key.is_none() && (header.instruction_count != 0 || header.resource_bytes != 0) {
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
        for index in 0..header.instruction_count {
            let offset = code.offset as u64;
            let opcode = code.u8()?;
            let arg_count = code.u8()?;
            let extra = code.u16()?;
            let line = lines.u32()?;
            let command = commands.get(opcode).ok_or(Error::Invalid {
                offset: offset as usize,
                reason: "opcode has no YSCM command",
            })?;

            let first = arguments.len();
            for _ in 0..arg_count {
                let argument = Argument::read(&mut descriptors, command.name, header)?;
                arguments.try_reserve(1)?;
                arguments.push(argument);
            }
            instructions.try_reserve(1)?;
            instructions.push(Instruction {
                index,
                offset,
                opcode,
                extra,
                line,
                arguments: first..arguments.len(),
            });
        }
        descriptors.finish()?;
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
