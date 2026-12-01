use super::{Error, Kind, Reader};

#[derive(Debug)]
pub struct Commands<'a> {
    pub reserved: u32,
    pub commands: Vec<Command<'a>>,
    pub trailing: &'a [u8],
}

#[derive(Debug)]
pub struct Command<'a> {
    pub name: &'a [u8],
    pub arguments: Vec<CommandArgument<'a>>,
}

#[derive(Debug)]
pub struct CommandArgument<'a> {
    pub name: &'a [u8],
    pub type_code: u8,
    pub flags: u8,
}

impl<'a> Commands<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, Error> {
        let (mut reader, _, _) = Reader::file(bytes, Kind::Commands)?;
        let count = reader.u32()?;
        let reserved = reader.u32()?;
        let commands = reader.records(count as usize, 2, |reader| {
            let name = reader.c_string()?;
            let count = reader.u8()?;
            let arguments = reader.records(usize::from(count), 3, |reader| {
                Ok(CommandArgument {
                    name: reader.c_string()?,
                    type_code: reader.u8()?,
                    flags: reader.u8()?,
                })
            })?;
            Ok(Command { name, arguments })
        })?;
        Ok(Self {
            reserved,
            commands,
            trailing: reader.remaining,
        })
    }

    /// Reads the table of a game to run. Builds of the engine share version
    /// numbers; one with another table has other register numbers too.
    pub fn read_supported(bytes: &'a [u8]) -> Result<Self, Error> {
        let (_, header, profile) = Reader::file(bytes, Kind::Commands)?;
        let table = Self::read(bytes)?;
        if table.commands.len() != profile.commands {
            return Err(Error::UnsupportedBuild {
                version: header.version,
                commands: table.commands.len(),
                supported: profile.commands,
            });
        }
        Ok(table)
    }

    pub fn get(&self, opcode: u8) -> Option<&Command<'a>> {
        self.commands.get(usize::from(opcode))
    }
}

#[derive(Debug)]
pub struct Labels<'a> {
    pub buckets: [u32; 256],
    pub labels: Vec<Label<'a>>,
}

#[derive(Debug)]
pub struct Label<'a> {
    pub name: &'a [u8],
    pub checksum: u32,
    pub instruction: u32,
    pub script_id: u16,
    pub if_depth: u8,
    pub loop_depth: u8,
}

impl<'a> Labels<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, Error> {
        let (mut reader, _, _) = Reader::file(bytes, Kind::Labels)?;
        let count = reader.u32()?;
        let mut buckets = [0; 256];
        for bucket in &mut buckets {
            *bucket = reader.u32()?;
        }
        let labels = reader.records(count as usize, 13, |reader| {
            let size = reader.u8()?;
            Ok(Label {
                name: reader.take(usize::from(size))?,
                checksum: reader.u32()?,
                instruction: reader.u32()?,
                script_id: reader.u16()?,
                if_depth: reader.u8()?,
                loop_depth: reader.u8()?,
            })
        })?;
        reader.finish()?;
        Ok(Self { buckets, labels })
    }
}

#[derive(Debug)]
pub struct Variables<'a> {
    pub variables: Vec<Variable<'a>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VariableScope {
    Global,
    Static,
    Folder,
}

#[derive(Debug)]
pub struct Variable<'a> {
    pub scope: VariableScope,
    pub extension: u8,
    pub script_id: u16,
    pub slot: u16,
    pub dimensions: Vec<u32>,
    pub initial: VariableInitial<'a>,
}

#[derive(Debug, PartialEq)]
pub enum VariableInitial<'a> {
    Unused,
    Integer(i64),
    Float(f64),
    StringExpression(&'a [u8]),
}

impl<'a> Variables<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, Error> {
        let (mut reader, _, profile) = Reader::file(bytes, Kind::Variables)?;
        let count = reader.u16()?;
        let minimum = 7 + usize::from(profile.variable_extension);
        let variables = reader.records(usize::from(count), minimum, |reader| {
            let scope = match reader.u8()? {
                1 => VariableScope::Global,
                2 => VariableScope::Static,
                3 => VariableScope::Folder,
                _ => return Err(reader.invalid("unknown variable scope")),
            };
            let extension = if profile.variable_extension {
                reader.u8()?
            } else {
                0
            };
            let script_id = reader.u16()?;
            let slot = reader.u16()?;
            let type_code = reader.u8()?;
            let count = reader.u8()?;
            let dimensions = reader.records(usize::from(count), 4, Reader::u32)?;
            let initial = match type_code {
                0 => VariableInitial::Unused,
                1 => VariableInitial::Integer(i64::from_le_bytes(reader.array()?)),
                2 => VariableInitial::Float(f64::from_le_bytes(reader.array()?)),
                3 => {
                    let size = reader.u16()?;
                    VariableInitial::StringExpression(reader.take(usize::from(size))?)
                }
                _ => return Err(reader.invalid("unknown variable type")),
            };
            Ok(Variable {
                scope,
                extension,
                script_id,
                slot,
                dimensions,
                initial,
            })
        })?;
        reader.finish()?;
        Ok(Self { variables })
    }
}

#[derive(Debug)]
pub struct ErrorMessages<'a> {
    pub reserved: u32,
    pub messages: Vec<(u32, &'a [u8])>,
}

impl<'a> ErrorMessages<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, Error> {
        let (mut reader, _, _) = Reader::file(bytes, Kind::Errors)?;
        let count = reader.u32()?;
        let reserved = reader.u32()?;
        let messages = reader.records(count as usize, 5, |reader| {
            Ok((reader.u32()?, reader.c_string()?))
        })?;
        reader.finish()?;
        Ok(Self { reserved, messages })
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct GlobalCounts {
    pub variables: u32,
    pub texts: u32,
}

impl GlobalCounts {
    pub fn read(bytes: &[u8]) -> Result<Self, Error> {
        let (mut reader, _, _) = Reader::file(bytes, Kind::Counts)?;
        let counts = Self {
            variables: reader.u32()?,
            texts: reader.u32()?,
        };
        reader.finish()?;
        Ok(counts)
    }
}

#[derive(Debug)]
pub struct Config<'a> {
    pub reserved: u32,
    pub compile: u32,
    pub width: u32,
    pub height: u32,
    pub settings: ConfigSettings<'a>,
    pub caption: &'a [u8],
    pub trailing: &'a [u8],
}

#[derive(Debug)]
pub enum ConfigSettings<'a> {
    Structured {
        enable: u32,
        image_slots: [u8; 8],
        sound_slots: [u8; 4],
        words: [u32; 9],
    },
    Raw(&'a [u8]),
}

impl<'a> Config<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, Error> {
        let (mut reader, _, profile) = Reader::file(bytes, Kind::Config)?;
        let reserved = reader.u32()?;
        let compile = reader.u32()?;
        reader.take(profile.dimensions_offset - reader.offset)?;
        let width = reader.u32()?;
        let height = reader.u32()?;
        let data = reader.take(profile.caption_offset - reader.offset)?;
        let settings = if profile.caption_offset == 76 {
            let mut settings = Reader::new(data);
            let enable = settings.u32()?;
            let image_slots = settings.array()?;
            let sound_slots = settings.array()?;
            let mut words = [0; 9];
            for word in &mut words {
                *word = settings.u32()?;
            }
            ConfigSettings::Structured {
                enable,
                image_slots,
                sound_slots,
                words,
            }
        } else {
            ConfigSettings::Raw(data)
        };
        let size = reader.u16()?;
        let caption = reader.take(usize::from(size))?;
        Ok(Self {
            reserved,
            compile,
            width,
            height,
            settings,
            caption,
            trailing: reader.remaining,
        })
    }
}

#[derive(Debug)]
pub struct ScriptIndex<'a> {
    pub scripts: Vec<ScriptIndexEntry<'a>>,
}

#[derive(Debug)]
pub struct ScriptIndexEntry<'a> {
    pub id: u32,
    pub source_path: &'a [u8],
    pub modified: u64,
    pub variables: u32,
    pub labels: u32,
    pub texts: Option<u32>,
}

impl<'a> ScriptIndexEntry<'a> {
    /// Source directory of the script, which shares folder-scope variables.
    /// A path without a separator is in the root folder, the empty name.
    pub fn folder(&self) -> &'a [u8] {
        Self::parent(self.source_path)
    }

    /// Candidate owners for a folder-scoped declaration, from nearest to root.
    pub fn folders(path: &[u8]) -> impl Iterator<Item = &[u8]> {
        std::iter::successors(Some(path), |path| {
            (!path.is_empty()).then(|| Self::parent(path))
        })
    }

    fn parent(path: &[u8]) -> &[u8] {
        let mut end = 0;
        let mut index = 0;
        while let Some(&byte) = path.get(index) {
            if matches!(byte, b'/' | b'\\') {
                end = index;
            }
            // A Shift-JIS lead byte owns the next byte, which may be 0x5c.
            index += if matches!(byte, 0x81..=0x9f | 0xe0..=0xfc) {
                2
            } else {
                1
            };
        }
        &path[..end]
    }
}

impl<'a> ScriptIndex<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, Error> {
        let (mut reader, _, profile) = Reader::file(bytes, Kind::Index)?;
        let count = reader.u32()?;
        let minimum = if profile.script_index_text_count {
            28
        } else {
            24
        };
        let scripts = reader.records(count as usize, minimum, |reader| {
            let id = reader.u32()?;
            let length = reader.u32()?;
            Ok(ScriptIndexEntry {
                id,
                source_path: reader.take(length as usize)?,
                modified: reader.u64()?,
                variables: reader.u32()?,
                labels: reader.u32()?,
                texts: profile
                    .script_index_text_count
                    .then(|| reader.u32())
                    .transpose()?,
            })
        })?;
        reader.finish()?;
        Ok(Self { scripts })
    }
}
