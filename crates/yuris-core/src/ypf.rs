//! Read standalone YPF version 481 archives.
//!
//! The archive owns a seekable source and keeps its index in memory. Entry
//! names are bytes after undoing the archive's XOR mask.

use std::collections::TryReserveError;
use std::fmt;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};

use crate::zlib;

pub use crate::zlib::Error as ZlibError;

const VERSION: u32 = 481;
const HEADER_SIZE: u64 = 32;
const MIN_RECORD_SIZE: u64 = 28;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Signature([u8; 4]),
    UnsupportedVersion(u32),
    Index(&'static str),
    Entry { index: usize, reason: &'static str },
    Allocation(TryReserveError),
    EntryIndex(usize),
    Zlib { index: usize, source: ZlibError },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::Signature(magic) => write!(f, "invalid YPF signature {:?}", magic.escape_ascii()),
            Self::UnsupportedVersion(version) => write!(f, "unsupported YPF version {version}"),
            Self::Index(reason) => write!(f, "invalid YPF index ({reason})"),
            Self::Entry { index, reason } => write!(f, "invalid YPF entry {index} ({reason})"),
            Self::Allocation(error) => write!(f, "cannot allocate YPF index ({error})"),
            Self::EntryIndex(index) => write!(f, "no YPF entry at index {index}"),
            Self::Zlib { index, source } => write!(f, "YPF entry {index} ({source})"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Allocation(error) => Some(error),
            Self::Zlib { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<TryReserveError> for Error {
    fn from(error: TryReserveError) -> Self {
        Self::Allocation(error)
    }
}

/// Metadata recorded in the index. The YPF checksums are exposed as stored.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    name: Vec<u8>,
    pub name_checksum: u32,
    pub file_type: u8,
    pub compressed: bool,
    pub unpacked_size: u32,
    pub packed_size: u32,
    pub offset: u64,
    pub checksum: u32,
}

impl Entry {
    pub fn raw_name(&self) -> &[u8] {
        &self.name
    }
}

#[derive(Debug)]
pub struct Archive<R> {
    source: BufReader<R>,
    entries: Vec<Entry>,
}

impl<R: Read + Seek> Archive<R> {
    pub fn open(mut source: R) -> Result<Self, Error> {
        let file_size = source.seek(SeekFrom::End(0))?;
        source.rewind()?;
        let mut source = BufReader::with_capacity(file_size.min(8192) as usize, source);
        let magic = read_array(&mut source)?;
        if &magic != b"YPF\0" {
            return Err(Error::Signature(magic));
        }
        let version = u32::from_le_bytes(read_array(&mut source)?);
        if version != VERSION {
            return Err(Error::UnsupportedVersion(version));
        }
        let count = u32::from_le_bytes(read_array(&mut source)?);
        let data_start = u64::from(u32::from_le_bytes(read_array(&mut source)?));
        let _: [u8; 16] = read_array(&mut source)?;
        let index_size = data_start
            .checked_sub(HEADER_SIZE)
            .filter(|_| data_start <= file_size)
            .ok_or(Error::Index("table lies outside the archive"))?;
        if u64::from(count) > index_size / MIN_RECORD_SIZE {
            return Err(Error::Index("entry count exceeds table size"));
        }

        let mut index = (&mut source).take(index_size);
        let mut entries = Vec::new();
        for number in 0..count as usize {
            let entry =
                read_entry(&mut index, data_start, file_size, number).map_err(
                    |error| match error {
                        Error::Io(io) if io.kind() == io::ErrorKind::UnexpectedEof => {
                            Error::Index("truncated record")
                        }
                        other => other,
                    },
                )?;
            entries.try_reserve(1)?;
            entries.push(entry);
        }
        if index.limit() != 0 {
            return Err(Error::Index("unused bytes after the last record"));
        }
        Ok(Self { source, entries })
    }

    pub fn version(&self) -> u32 {
        VERSION
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Stream one entry's contents to `output`. On error, `output` may have
    /// received a prefix of the entry.
    pub fn write_entry(&mut self, index: usize, output: &mut impl Write) -> Result<(), Error> {
        let entry = self.entries.get(index).ok_or(Error::EntryIndex(index))?;
        self.source.seek(SeekFrom::Start(entry.offset))?;
        let mut packed = (&mut self.source).take(u64::from(entry.packed_size));
        if entry.compressed {
            zlib::inflate(&mut packed, output, entry.unpacked_size)
                .and_then(|()| {
                    if packed.limit() == 0 {
                        Ok(())
                    } else {
                        Err(ZlibError::TrailingData)
                    }
                })
                .map_err(|source| Error::Zlib { index, source })?;
        } else if io::copy(&mut packed, output)? != u64::from(entry.packed_size) {
            return Err(Error::Entry {
                index,
                reason: "truncated stored data",
            });
        }
        Ok(())
    }
}

fn read_entry(
    reader: &mut impl Read,
    data_start: u64,
    file_size: u64,
    index: usize,
) -> Result<Entry, Error> {
    let invalid = |reason| Error::Entry { index, reason };
    let name_checksum = u32::from_le_bytes(read_array(reader)?);
    let [encoded_length] = read_array(reader)?;
    let name_length = decode_length(encoded_length);
    if name_length == 0 {
        return Err(invalid("empty name"));
    }
    let mut name_bytes = [0; 255];
    let name_bytes = &mut name_bytes[..usize::from(name_length)];
    reader.read_exact(name_bytes)?;
    let [file_type, flag] = read_array(reader)?;
    let compressed = match flag {
        0 => false,
        1 => true,
        _ => return Err(invalid("unknown compression flag")),
    };
    let unpacked_size = u32::from_le_bytes(read_array(reader)?);
    let packed_size = u32::from_le_bytes(read_array(reader)?);
    let offset = u64::from_le_bytes(read_array(reader)?);
    let checksum = u32::from_le_bytes(read_array(reader)?);
    if offset < data_start
        || offset
            .checked_add(u64::from(packed_size))
            .is_none_or(|end| end > file_size)
    {
        return Err(invalid("data range lies outside the payload"));
    }
    if !compressed && unpacked_size != packed_size {
        return Err(invalid("stored sizes differ"));
    }

    let mut name = Vec::new();
    name.try_reserve_exact(name_bytes.len())?;
    name.extend(name_bytes.iter().map(|byte| byte ^ 0xff));
    Ok(Entry {
        name,
        name_checksum,
        file_type,
        compressed,
        unpacked_size,
        packed_size,
        offset,
        checksum,
    })
}

fn read_array<const N: usize>(reader: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn decode_length(encoded: u8) -> u8 {
    const SWAPS: [(u8, u8); 12] = [
        (3, 72),
        (6, 53),
        (9, 11),
        (12, 16),
        (13, 19),
        (17, 25),
        (21, 27),
        (28, 30),
        (32, 35),
        (38, 41),
        (44, 47),
        (46, 50),
    ];
    let length = !encoded;
    for (left, right) in SWAPS {
        if length == left {
            return right;
        }
        if length == right {
            return left;
        }
    }
    length
}

#[cfg(test)]
mod tests;
