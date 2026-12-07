//! Read save-directory metadata from one explicitly selected PE32 image.
use sha2::{Digest, Sha256};

pub(super) const MAX_IMAGE: usize = 8 * 1024 * 1024;
const READ: u32 = 0x4000_0000;
const WRITE: u32 = 0x8000_0000;
const EXECUTE: u32 = 0x2000_0000;
const PREFIX: &[u8] = b"\x57\x56\x55\x81\xec\x10\x02\0\0\x8d\xb4\x24\x08\x01\0\0\xbf";
const ROLES: [&[usize]; 12] = [
    &[17],                                     // Engine directory.
    &[39],                                     // Settings filename.
    &[71],                                     // Open mode.
    &[153, 165, 177, 189, 255, 421, 481],      // Save mode byte.
    &[209],                                    // Product literal.
    &[214],                                    // Vendor literal.
    &[219],                                    // Tail format.
    &[233, 291, 311, 341, 371, 391, 431, 451], // Save buffer.
    &[238],                                    // Default relative save path.
    &[296, 376],                               // Documents buffer.
    &[316],                                    // My Games suffix.
    &[436],                                    // AppData buffer.
];
const CALLS: [usize; 6] = [77, 96, 131, 137, 200, 225];
const READER_HASH: [u8; 32] = [
    0x7d, 0x5d, 0x2e, 0xe2, 0x46, 0x0a, 0xf8, 0xd2, 0x21, 0x1b, 0x70, 0x9b, 0x5b, 0x56, 0x1d, 0x7d,
    0xdc, 0xbf, 0x71, 0xd0, 0x7c, 0xb2, 0x0b, 0x25, 0x16, 0x9e, 0xbd, 0x6f, 0x63, 0x49, 0x69, 0xb1,
];
const FORMATTER_HASH: [u8; 32] = [
    0x6e, 0x45, 0xec, 0x3d, 0xc9, 0x34, 0xd8, 0x9a, 0x58, 0xe2, 0x2e, 0xee, 0x73, 0xba, 0xd6, 0x02,
    0x33, 0x3e, 0x9f, 0xd5, 0x47, 0xb5, 0x01, 0xcc, 0x5a, 0x34, 0x0a, 0xfa, 0x15, 0x0c, 0x7c, 0x77,
];

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Identity {
    pub vendor: Vec<u8>,
    pub product: Vec<u8>,
}

struct Section {
    rva: usize,
    length: usize,
    raw: usize,
    raw_length: usize,
    flags: u32,
}

struct Image<'a> {
    data: &'a [u8],
    base: u32,
    sections: Vec<Section>,
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn half(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        data.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn target(entry: u32, code: &[u8], offset: usize) -> Option<u32> {
    u32::try_from(i64::from(entry) + offset as i64 + 4 + i64::from(word(code, offset)? as i32)).ok()
}

impl<'a> Image<'a> {
    fn read(data: &'a [u8]) -> Option<Self> {
        if !(64..=MAX_IMAGE).contains(&data.len()) || data.get(..2)? != b"MZ" {
            return None;
        }
        let pe = word(data, 0x3c)? as usize;
        if data.get(pe..pe.checked_add(6)?)? != b"PE\0\0\x4c\x01" {
            return None;
        }
        let count = usize::from(half(data, pe.checked_add(6)?)?);
        let optional_size = usize::from(half(data, pe.checked_add(20)?)?);
        let optional = pe.checked_add(24)?;
        if !(1..=96).contains(&count) || optional_size < 96 || half(data, optional)? != 0x10b {
            return None;
        }
        let table = optional.checked_add(optional_size)?;
        data.get(optional..table)?;
        data.get(table..table.checked_add(count * 40)?)?;
        let base = word(data, optional + 28)?;
        let size = word(data, optional + 56)? as usize;
        if u64::from(base) + size as u64 > 1u64 << 32 {
            return None;
        }
        let mut sections = Vec::with_capacity(count);
        for index in 0..count {
            let at = table + index * 40;
            let rva = word(data, at + 12)? as usize;
            let raw_length = word(data, at + 16)? as usize;
            let raw = word(data, at + 20)? as usize;
            let length = (word(data, at + 8)? as usize).max(raw_length);
            data.get(raw..raw.checked_add(raw_length)?)?;
            if rva.checked_add(length)? > size {
                return None;
            }
            sections.push(Section {
                rva,
                length,
                raw,
                raw_length,
                flags: word(data, at + 36)?,
            });
        }
        sections.sort_by_key(|section| section.rva);
        if sections
            .windows(2)
            .any(|pair| pair[0].rva + pair[0].length > pair[1].rva)
        {
            return None;
        }
        Some(Self {
            data,
            base,
            sections,
        })
    }

    fn section(&self, va: u32, length: usize, flags: u32) -> Option<&Section> {
        let rva = va.checked_sub(self.base)? as usize;
        let end = rva.checked_add(length)?;
        self.sections.iter().find(|section| {
            section.rva <= rva
                && end <= section.rva + section.length
                && section.flags & flags == flags
        })
    }

    fn bytes(&self, va: u32, length: usize, flags: u32) -> Option<&'a [u8]> {
        let section = self.section(va, length, flags)?;
        let offset = (va - self.base) as usize - section.rva;
        if offset.checked_add(length)? > section.raw_length {
            return None;
        }
        self.data
            .get(section.raw + offset..section.raw + offset + length)
    }

    fn string(&self, va: u32) -> Option<&'a [u8]> {
        let section = self.section(va, 1, READ)?;
        let offset = (va - self.base) as usize - section.rva;
        let length = section.raw_length.checked_sub(offset)?.min(256);
        let bytes = self.bytes(va, length, READ)?;
        Some(&bytes[..bytes.iter().position(|&byte| byte == 0)?])
    }

    fn caller(&self, entry: u32) -> bool {
        self.sections
            .iter()
            .filter(|s| s.flags & EXECUTE != 0)
            .any(|section| {
                self.data[section.raw..section.raw + section.raw_length]
                    .windows(5)
                    .enumerate()
                    .any(|(offset, code)| {
                        code[0] == 0xe8
                            && u32::try_from(
                                u64::from(self.base) + section.rva as u64 + offset as u64,
                            )
                            .ok()
                            .and_then(|at| target(at, code, 1))
                                == Some(entry)
                    })
            })
    }
}

fn candidate(image: &Image<'_>, entry: u32) -> Option<Identity> {
    let body = image.bytes(entry, 490, READ | EXECUTE)?;
    let mut normalized = [0; 490];
    normalized.copy_from_slice(body);
    for offsets in ROLES {
        for &offset in offsets {
            normalized[offset..offset + 4].fill(0);
        }
    }
    for offset in CALLS {
        normalized[offset..offset + 4].fill(0);
    }
    let hash: [u8; 32] = Sha256::digest(normalized).into();
    if hash != READER_HASH {
        return None;
    }
    let mut roles = [0; 12];
    for (index, offsets) in ROLES.iter().enumerate() {
        roles[index] = word(body, offsets[0])?;
        if offsets
            .iter()
            .any(|&offset| word(body, offset) != Some(roles[index]))
        {
            return None;
        }
    }
    let globals = [
        (roles[0], 261),
        (roles[3], 1),
        (roles[7], 261),
        (roles[9], 261),
        (roles[11], 261),
    ];
    for (index, &(va, size)) in globals.iter().enumerate() {
        image.section(va, size, READ | WRITE)?;
        if globals[..index].iter().any(|&(other, n)| {
            u64::from(va) < u64::from(other) + n as u64
                && u64::from(other) < u64::from(va) + size as u64
        }) {
            return None;
        }
    }
    for (index, expected) in [
        (1, b"\\yssfs.dat".as_slice()),
        (2, b"rb"),
        (6, b"\\%s_SaveData\\%s\\save\\"),
        (8, b"save\\"),
        (10, b"\\My Games"),
    ] {
        if image.string(roles[index])? != expected {
            return None;
        }
    }
    for offset in CALLS {
        image.bytes(target(entry, body, offset)?, 1, EXECUTE)?;
    }
    let formatter_at = target(entry, body, 225)?;
    let formatter = image.bytes(formatter_at, 82, READ | EXECUTE)?;
    let mut normalized = [0; 82];
    normalized.copy_from_slice(formatter);
    for offset in [42, 71] {
        image.bytes(target(formatter_at, formatter, offset)?, 1, EXECUTE)?;
        normalized[offset..offset + 4].fill(0);
    }
    let hash: [u8; 32] = Sha256::digest(normalized).into();
    if hash != FORMATTER_HASH {
        return None;
    }
    let (vendor, product) = (image.string(roles[5])?, image.string(roles[4])?);
    if vendor.is_empty() || product.is_empty() || vendor.len() + product.len() + 17 >= 256 {
        return None;
    }
    Some(Identity {
        vendor: vendor.to_vec(),
        product: product.to_vec(),
    })
}

pub(super) fn identify(data: &[u8]) -> Option<Identity> {
    let image = Image::read(data)?;
    let mut found = None;
    for section in image.sections.iter().filter(|s| s.flags & EXECUTE != 0) {
        for (offset, bytes) in data[section.raw..section.raw + section.raw_length]
            .windows(PREFIX.len())
            .enumerate()
        {
            if bytes != PREFIX {
                continue;
            }
            let entry =
                u32::try_from(u64::from(image.base) + section.rva as u64 + offset as u64).ok()?;
            if let Some(identity) = candidate(&image, entry) {
                // An unused duplicate is ambiguous too. Never choose the first body.
                if found.is_some() {
                    return None;
                }
                found = Some((entry, identity));
            }
        }
    }
    let (entry, identity) = found?;
    image.caller(entry).then_some(identity)
}

#[cfg(test)]
mod tests;
