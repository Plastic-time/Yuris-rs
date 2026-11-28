use super::Entry;

#[derive(Clone, Copy, Debug)]
pub(super) enum OffsetWidth {
    U32,
    U64,
}

impl OffsetWidth {
    fn bytes(self) -> u64 {
        match self {
            Self::U32 => 4,
            Self::U64 => 8,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    relative_index_size: bool,
    pub(super) offset: OffsetWidth,
    swaps: &'static [(u8, u8)],
    hash: NameHash,
    fallback_mask: Option<u8>,
}

const COMMON_SWAPS: [(u8, u8); 12] = [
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
const EARLY_SWAPS: &[(u8, u8)] = COMMON_SWAPS.split_at(2).1;
const LATE_SWAPS: [(u8, u8); 12] = [
    (3, 10),
    (6, 53),
    (9, 11),
    (12, 16),
    (13, 19),
    (17, 24),
    (20, 46),
    (21, 27),
    (28, 30),
    (32, 35),
    (38, 41),
    (44, 47),
];

const LEGACY: Layout = Layout {
    relative_index_size: true,
    offset: OffsetWidth::U32,
    swaps: &COMMON_SWAPS,
    hash: NameHash::Crc32,
    fallback_mask: None,
};
const WIDE: Layout = Layout {
    relative_index_size: false,
    offset: OffsetWidth::U64,
    swaps: &COMMON_SWAPS,
    hash: NameHash::Murmur2,
    fallback_mask: None,
};
pub(super) const V481: Layout = Layout {
    fallback_mask: Some(0xff),
    ..WIDE
};

pub(super) fn layouts(version: u32) -> Option<&'static [Layout]> {
    let layouts: &[Layout] = match version {
        247 => &[Layout {
            swaps: EARLY_SWAPS,
            hash: NameHash::Adler32,
            ..LEGACY
        }],
        290 => &[LEGACY],
        481 => &[V481],
        490 => &[WIDE],
        500 => &[
            Layout {
                relative_index_size: false,
                ..LEGACY
            },
            Layout {
                swaps: &LATE_SWAPS,
                ..WIDE
            },
        ],
        _ => return None,
    };
    Some(layouts)
}

impl Layout {
    pub(super) fn data_start(self, index_field: u32, header_size: u64) -> u64 {
        u64::from(index_field)
            + if self.relative_index_size {
                header_size
            } else {
                0
            }
    }

    pub(super) fn min_record(self) -> u64 {
        20 + self.offset.bytes()
    }

    pub(super) fn name_length(self, encoded: u8) -> u8 {
        let length = !encoded;
        for &(left, right) in self.swaps {
            if length == left {
                return right;
            }
            if length == right {
                return left;
            }
        }
        length
    }

    pub(super) fn filename_mask(self, entries: &[Entry]) -> Option<u8> {
        let Some(first) = entries.first() else {
            return Some(0);
        };
        let mut masks = (0..=u8::MAX).filter(|&mask| {
            self.hash.matches(first, mask)
                && entries[1..]
                    .iter()
                    .all(|entry| self.hash.matches(entry, mask))
        });
        match (masks.next(), masks.next()) {
            (Some(mask), None) => Some(mask),
            (None, _) => self.fallback_mask,
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum NameHash {
    Adler32,
    Crc32,
    Murmur2,
}

impl NameHash {
    fn matches(self, entry: &Entry, mask: u8) -> bool {
        let mut name = [0; 255];
        let decoded = &mut name[..entry.name.len()];
        for (byte, &encrypted) in decoded.iter_mut().zip(&entry.name) {
            *byte = encrypted ^ mask;
        }

        let hash = match self {
            Self::Adler32 => adler32(decoded),
            Self::Crc32 => crc32(decoded),
            Self::Murmur2 => murmur2(decoded),
        };
        hash == entry.name_checksum
    }
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let polynomial = if crc & 1 == 0 { 0 } else { 0xedb8_8320 };
            crc = (crc >> 1) ^ polynomial;
        }
    }
    !crc
}

fn murmur2(bytes: &[u8]) -> u32 {
    const M: u32 = 0x5bd1_e995;
    let mut hash = bytes.len() as u32;
    let (words, tail) = bytes.as_chunks::<4>();
    for &word in words {
        let mixed = u32::from_le_bytes(word).wrapping_mul(M);
        hash = hash.wrapping_mul(M) ^ (mixed ^ (mixed >> 24)).wrapping_mul(M);
    }
    if !tail.is_empty() {
        for (index, &byte) in tail.iter().enumerate() {
            hash ^= u32::from(byte) << (8 * index);
        }
        hash = hash.wrapping_mul(M);
    }
    hash = (hash ^ (hash >> 13)).wrapping_mul(M);
    hash ^ (hash >> 15)
}
