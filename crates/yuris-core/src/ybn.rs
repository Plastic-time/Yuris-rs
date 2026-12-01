//! YU-RIS compiled scripts and their companion tables.

use std::collections::TryReserveError;
use std::fmt;

mod expression;
mod profile;
mod script;
mod tables;

pub use expression::{Expression, Token, VariableForm};
pub(crate) use profile::{RegisterLayout, registers};
pub use script::{Argument, ArgumentKind, Instruction, Script, ScriptHeader};
pub use tables::{
    Command, CommandArgument, Commands, Config, ConfigSettings, ErrorMessages, GlobalCounts, Label,
    Labels, ScriptIndex, ScriptIndexEntry, Variable, VariableInitial, VariableScope, Variables,
};

pub fn supports_version(version: u32) -> bool {
    profile::for_version(version).is_some()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Script,
    Commands,
    Labels,
    Variables,
    Errors,
    Counts,
    Config,
    Index,
}

impl Kind {
    pub fn magic(self) -> &'static str {
        match self {
            Self::Script => "YSTB",
            Self::Commands => "YSCM",
            Self::Labels => "YSLB",
            Self::Variables => "YSVR",
            Self::Errors => "YSER",
            Self::Counts => "YSTD",
            Self::Config => "YSCF",
            Self::Index => "YSTL",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Header {
    pub kind: Kind,
    pub version: u32,
}

impl Header {
    pub fn read(bytes: &[u8]) -> Result<Self, Error> {
        let mut reader = Reader::new(bytes);
        let magic = reader.array()?;
        let kind = match &magic {
            b"YSTB" => Kind::Script,
            b"YSCM" => Kind::Commands,
            b"YSLB" => Kind::Labels,
            b"YSVR" => Kind::Variables,
            b"YSER" => Kind::Errors,
            b"YSTD" => Kind::Counts,
            b"YSCF" => Kind::Config,
            b"YSTL" => Kind::Index,
            _ => return Err(Error::Signature(magic)),
        };
        Ok(Self {
            kind,
            version: reader.u32()?,
        })
    }
}

#[derive(Debug)]
pub enum Error {
    Signature([u8; 4]),
    WrongKind {
        expected: Kind,
        actual: Kind,
    },
    UnsupportedVersion(u32),
    UnsupportedBuild {
        version: u32,
        commands: usize,
        supported: usize,
    },
    Truncated {
        offset: usize,
        requested: usize,
        remaining: usize,
    },
    Invalid {
        offset: usize,
        reason: &'static str,
    },
    MissingKey,
    Allocation(TryReserveError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Signature(magic) => {
                write!(f, "unknown YBN signature \"{}\"", magic.escape_ascii())
            }
            Self::WrongKind { expected, actual } => {
                write!(f, "expected {}, found {}", expected.magic(), actual.magic())
            }
            Self::UnsupportedVersion(version) => write!(f, "unsupported YBN version {version}"),
            Self::UnsupportedBuild {
                version,
                commands,
                supported,
            } => write!(
                f,
                "unsupported build of version {version}: its command table has {commands} entries, the supported one has {supported}"
            ),
            Self::Truncated {
                offset,
                requested,
                remaining,
            } => {
                write!(
                    f,
                    "truncated YBN at 0x{offset:x} (need {requested} bytes, have {remaining})"
                )
            }
            Self::Invalid { offset, reason } => write!(f, "invalid YBN at 0x{offset:x} ({reason})"),
            Self::MissingKey => f.write_str("YSTB needs a key from a script in the same build"),
            Self::Allocation(error) => write!(f, "cannot allocate YBN data ({error})"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Allocation(error) => Some(error),
            _ => None,
        }
    }
}

impl From<TryReserveError> for Error {
    fn from(error: TryReserveError) -> Self {
        Self::Allocation(error)
    }
}

struct Reader<'a> {
    remaining: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            remaining: bytes,
            offset: 0,
        }
    }

    fn file(bytes: &'a [u8], expected: Kind) -> Result<(Self, Header, profile::Profile), Error> {
        let header = Header::read(bytes)?;
        if header.kind != expected {
            return Err(Error::WrongKind {
                expected,
                actual: header.kind,
            });
        }
        let profile = profile::for_version(header.version)
            .ok_or(Error::UnsupportedVersion(header.version))?;
        Ok((
            Self {
                remaining: &bytes[8..],
                offset: 8,
            },
            header,
            profile,
        ))
    }

    fn take(&mut self, size: usize) -> Result<&'a [u8], Error> {
        let (value, rest) = self
            .remaining
            .split_at_checked(size)
            .ok_or_else(|| self.truncated(size))?;
        self.remaining = rest;
        self.offset += size;
        Ok(value)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let (value, rest) = self
            .remaining
            .split_first_chunk()
            .ok_or_else(|| self.truncated(N))?;
        self.remaining = rest;
        self.offset += N;
        Ok(*value)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        let [byte] = self.array()?;
        Ok(byte)
    }

    fn u16(&mut self) -> Result<u16, Error> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, Error> {
        self.array().map(u64::from_le_bytes)
    }

    fn c_string(&mut self) -> Result<&'a [u8], Error> {
        let size = self
            .remaining
            .iter()
            .position(|&byte| byte == 0)
            .ok_or_else(|| self.invalid("unterminated string"))?;
        let bytes = self.take(size)?;
        self.take(1)?;
        Ok(bytes)
    }

    fn records<T>(
        &mut self,
        count: usize,
        min_size: usize,
        mut read: impl FnMut(&mut Self) -> Result<T, Error>,
    ) -> Result<Vec<T>, Error> {
        if count > self.remaining.len() / min_size {
            return Err(self.invalid("record count exceeds remaining data"));
        }
        let mut records = Vec::new();
        for _ in 0..count {
            let item = read(self)?;
            records.try_reserve(1)?;
            records.push(item);
        }
        Ok(records)
    }

    fn finish(&self) -> Result<(), Error> {
        if self.remaining.is_empty() {
            Ok(())
        } else {
            Err(self.invalid("trailing data"))
        }
    }

    fn truncated(&self, requested: usize) -> Error {
        Error::Truncated {
            offset: self.offset,
            requested,
            remaining: self.remaining.len(),
        }
    }

    fn invalid(&self, reason: &'static str) -> Error {
        Error::Invalid {
            offset: self.offset,
            reason,
        }
    }
}

#[cfg(test)]
mod tests;
