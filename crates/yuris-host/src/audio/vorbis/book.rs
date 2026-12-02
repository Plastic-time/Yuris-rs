use super::bits::{Bits, Error, Result, ilog};

#[derive(Clone, Copy)]
struct Node {
    branches: [usize; 2],
    symbol: usize,
}

const NONE: usize = usize::MAX;

impl Node {
    fn empty() -> Self {
        Self {
            branches: [NONE; 2],
            symbol: NONE,
        }
    }
}

#[derive(Clone, Copy)]
struct Fast {
    consumed: u32,
    node: usize,
}

pub(super) struct Book {
    pub dimensions: usize,
    pub entries: usize,
    tree: Vec<Node>,
    fast: [Fast; 256],
    single: Option<usize>,
    lookup: u32,
    minimum: f64,
    delta: f64,
    sequence: bool,
    multiplicands: Vec<u32>,
}

impl Book {
    pub fn read(bits: &mut Bits<'_>, budget: &mut usize) -> Result<Self> {
        if bits.read(24)? != 0x564342 {
            return Err(Error::Invalid("invalid Vorbis codebook sync"));
        }
        let dimensions = bits.read(16)? as usize;
        let entries = bits.read(24)? as usize;
        if dimensions == 0 || entries == 0 {
            return Err(Error::Invalid("empty Vorbis codebook"));
        }
        charge(budget, entries, std::mem::size_of::<u8>())?;
        let mut lengths = vec![0u8; entries];
        if bits.flag()? {
            let mut current = 0;
            let mut length = bits.read(5)? as u8 + 1;
            while current < entries {
                if length > 32 {
                    return Err(Error::Invalid("Vorbis codeword exceeds 32 bits"));
                }
                let count = bits.read(ilog(entries - current))? as usize;
                if count > entries - current {
                    return Err(Error::Invalid("Vorbis codebook length run exceeds entries"));
                }
                lengths[current..current + count].fill(length);
                current += count;
                length += 1;
            }
        } else {
            let sparse = bits.flag()?;
            for length in &mut lengths {
                if !sparse || bits.flag()? {
                    *length = bits.read(5)? as u8 + 1;
                }
            }
        }
        let active = lengths.iter().filter(|&&length| length != 0).count();
        charge(
            budget,
            active.saturating_mul(2).saturating_add(1),
            std::mem::size_of::<Node>(),
        )?;
        let (tree, single) = make_tree(&lengths)?;
        let fast = std::array::from_fn(|prefix| {
            let mut node = 0;
            let mut consumed = 0;
            while consumed < 8 && tree[node].symbol == NONE {
                node = tree[node].branches[prefix >> consumed & 1];
                consumed += 1;
                if node == NONE {
                    break;
                }
            }
            Fast { consumed, node }
        });
        let lookup = bits.read(4)?;
        let mut book = Self {
            dimensions,
            entries,
            tree,
            fast,
            single,
            lookup,
            minimum: 0.0,
            delta: 0.0,
            sequence: false,
            multiplicands: Vec::new(),
        };
        if lookup > 2 {
            return Err(Error::Invalid("reserved Vorbis codebook lookup type"));
        }
        if lookup != 0 {
            book.minimum = unpack_float(bits.read(32)?);
            book.delta = unpack_float(bits.read(32)?);
            let width = bits.read(4)? + 1;
            book.sequence = bits.flag()?;
            let count = if lookup == 1 {
                lookup1_values(entries, dimensions)
            } else {
                entries
                    .checked_mul(dimensions)
                    .ok_or(Error::Invalid("Vorbis lookup size overflow"))?
            };
            if count > bits.remaining() / width as usize {
                return Err(Error::End);
            }
            charge(budget, count, std::mem::size_of::<u32>())?;
            book.multiplicands
                .try_reserve_exact(count)
                .map_err(|_| Error::Invalid("Vorbis lookup allocation failed"))?;
            for _ in 0..count {
                book.multiplicands.push(bits.read(width)?);
            }
        }
        Ok(book)
    }

    pub fn has_lookup(&self) -> bool {
        self.lookup != 0
    }

    pub fn scalar(&self, bits: &mut Bits<'_>) -> Result<usize> {
        if self.tree.len() == 1 {
            return Err(Error::Invalid("empty Vorbis codebook used for decoding"));
        }
        if let Some(symbol) = self.single {
            bits.read(1)?;
            return Ok(symbol);
        }
        let mut node = 0;
        if bits.remaining() >= 8 {
            let quick = self.fast[bits.peek(8)? as usize];
            bits.consume(quick.consumed);
            node = quick.node;
            if node == NONE {
                return Err(Error::Invalid("invalid Vorbis Huffman path"));
            }
        }
        loop {
            if self.tree[node].symbol != NONE {
                return Ok(self.tree[node].symbol);
            }
            node = self.tree[node].branches[bits.read(1)? as usize];
            if node == NONE {
                return Err(Error::Invalid("invalid Vorbis Huffman path"));
            }
        }
    }

    pub fn vector<'a>(&'a self, bits: &mut Bits<'_>) -> Result<Values<'a>> {
        if self.lookup == 0 {
            return Err(Error::Invalid("scalar Vorbis codebook used as vector"));
        }
        let entry = self.scalar(bits)?;
        Ok(Values {
            book: self,
            entry,
            component: 0,
            last: 0.0,
        })
    }
}

pub(super) struct Values<'a> {
    book: &'a Book,
    entry: usize,
    component: usize,
    last: f64,
}

impl Iterator for Values<'_> {
    type Item = f64;
    fn next(&mut self) -> Option<f64> {
        if self.component == self.book.dimensions {
            return None;
        }
        let index = if self.book.lookup == 1 {
            let index = self.entry % self.book.multiplicands.len();
            self.entry /= self.book.multiplicands.len();
            index
        } else {
            self.entry * self.book.dimensions + self.component
        };
        let value = f64::from(self.book.multiplicands[index]) * self.book.delta
            + self.book.minimum
            + self.last;
        if self.book.sequence {
            self.last = value;
        }
        self.component += 1;
        Some(value)
    }
}

fn charge(budget: &mut usize, count: usize, width: usize) -> Result<()> {
    let bytes = count
        .checked_mul(width)
        .ok_or(Error::Invalid("Vorbis setup size overflow"))?;
    *budget = budget.checked_sub(bytes).ok_or(Error::Invalid(
        "Vorbis setup exceeds input-derived allocation budget",
    ))?;
    Ok(())
}

fn make_tree(lengths: &[u8]) -> Result<(Vec<Node>, Option<usize>)> {
    // Validate the Kraft sum before allocating a tree. Otherwise an invalid
    // book can build unary paths beyond the prepaid complete-tree bound.
    let mut counts = [0usize; 33];
    for &length in lengths {
        *counts
            .get_mut(usize::from(length))
            .ok_or(Error::Invalid("Vorbis codeword exceeds 32 bits"))? += 1;
    }
    let active: usize = counts[1..].iter().sum();
    if active == 1 && counts[1] != 1 {
        return Err(Error::Invalid(
            "single-entry Vorbis codeword length is not one",
        ));
    }
    let mut available = 1u64;
    for &count in &counts[1..] {
        available = (available << 1)
            .checked_sub(count as u64)
            .ok_or(Error::Invalid("overspecified Vorbis Huffman tree"))?;
    }
    if active > 1 && available != 0 {
        return Err(Error::Invalid("underspecified Vorbis Huffman tree"));
    }
    let node_limit = if active < 2 {
        active + 1
    } else {
        active
            .checked_mul(2)
            .and_then(|count| count.checked_sub(1))
            .ok_or(Error::Invalid("Vorbis Huffman node count overflow"))?
    };
    let mut tree = Vec::new();
    tree.try_reserve_exact(node_limit)
        .map_err(|_| Error::Invalid("Vorbis Huffman tree allocation failed"))?;
    tree.push(Node::empty());
    if active == 0 {
        return Ok((tree, None));
    }
    let single = if active == 1 {
        lengths.iter().position(|&length| length != 0)
    } else {
        None
    };
    // Leftmost available prefixes have at most one frontier entry per depth.
    // Codewords are at most 32 bits, so this workspace needs no heap storage.
    let mut free = [(0u32, 0u8); 32];
    let mut free_len = 1;
    for (symbol, &length) in lengths
        .iter()
        .enumerate()
        .filter(|&(_, &length)| length != 0)
    {
        let selected = free[..free_len]
            .iter()
            .enumerate()
            .filter(|(_, (_, depth))| *depth <= length)
            .min_by_key(|(_, (prefix, _))| *prefix)
            .map(|(index, _)| index)
            .ok_or(Error::Invalid("overspecified Vorbis Huffman tree"))?;
        let (prefix, depth) = free[selected];
        free_len -= 1;
        free[selected] = free[free_len];
        for split in depth..length {
            *free.get_mut(free_len).ok_or(Error::Invalid(
                "Vorbis Huffman prefix count exceeds codeword width",
            ))? = (prefix | (1u32 << (31 - split)), split + 1);
            free_len += 1;
        }
        let mut node = 0;
        for bit in 0..length {
            let branch = (prefix >> (31 - bit) & 1) as usize;
            if tree[node].branches[branch] == NONE {
                let index = tree.len();
                tree.push(Node::empty());
                tree[node].branches[branch] = index;
            }
            node = tree[node].branches[branch];
        }
        tree[node].symbol = symbol;
    }
    Ok((tree, single))
}

fn unpack_float(value: u32) -> f64 {
    let mantissa = f64::from(value & 0x1f_ffff);
    let exponent = ((value & 0x7fe0_0000) >> 21) as i32;
    let signed = if value & 0x8000_0000 != 0 {
        -mantissa
    } else {
        mantissa
    };
    signed * 2f64.powi(exponent - 788)
}

fn lookup1_values(entries: usize, dimensions: usize) -> usize {
    let mut low = 1usize;
    let mut high = entries;
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        let mut value = 1usize;
        for _ in 0..dimensions {
            value = match value.checked_mul(middle) {
                Some(value) if value <= entries => value,
                _ => entries + 1,
            };
            if value > entries || middle == 1 {
                break;
            }
        }
        if value <= entries {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    low
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::tests::BitWriter;

    #[test]
    fn unused_empty_sparse_books_are_retained_but_cannot_decode_a_symbol() {
        let mut writer = BitWriter::default();
        writer.put(0x564342, 24);
        writer.put(1, 16);
        writer.put(3, 24);
        writer.put(0, 1); // Unordered.
        writer.put(1, 1); // Sparse, with all three entries unused.
        writer.put(0, 3);
        writer.put(0, 4); // No VQ lookup.
        let book = Book::read(&mut Bits::new(&writer.bytes), &mut 1000).unwrap();
        assert!(book.scalar(&mut Bits::new(&[0x35])).is_err());
        assert!(matches!(
            book.scalar(&mut Bits::new(&[])),
            Err(Error::Invalid(_))
        ));
        assert!(book.vector(&mut Bits::new(&[0x35])).is_err());
    }

    fn vector_book(lookup: u32, sequence: bool) -> Vec<u8> {
        let mut writer = BitWriter::default();
        writer.put(0x564342, 24);
        writer.put(2, 16);
        writer.put(4, 24);
        writer.put(1, 1);
        writer.put(1, 5);
        writer.put(4, 3); // Four ordered 2-bit words.
        writer.put(lookup, 4);
        writer.put(0x8000_0000 | (786 << 21) | 1, 32); // -0.25.
        writer.put((787 << 21) | 3, 32); // 1.5.
        writer.put(4, 4);
        writer.put(u32::from(sequence), 1);
        if lookup == 1 {
            writer.put(3, 5);
            writer.put(7, 5);
        } else {
            for value in [3, 7, 11, 17, 19, 23, 29, 31] {
                writer.put(value, 5);
            }
        }
        writer.bytes
    }

    #[test]
    fn ordered_huffman_and_both_vector_lookup_types_preserve_sequence_addition() {
        let mut mixed = BitWriter::default();
        mixed.put(0x564342, 24);
        mixed.put(1, 16);
        mixed.put(4, 24);
        mixed.put(1, 1);
        mixed.put(0, 5);
        mixed.put(1, 3);
        mixed.put(1, 2);
        mixed.put(2, 2);
        mixed.put(0, 4);
        let book = Book::read(&mut Bits::new(&mixed.bytes), &mut 10000).unwrap();
        for (symbol, code) in [0, 1, 3, 7].into_iter().enumerate() {
            assert_eq!(book.scalar(&mut Bits::new(&[code])).unwrap(), symbol);
        }
        for (lookup, sequence, code, expected) in [
            (1, false, 2, [10.25, 4.25]),
            (1, true, 2, [10.25, 14.5]),
            (2, false, 1, [28.25, 34.25]),
            (2, true, 1, [28.25, 62.5]),
        ] {
            let bytes = vector_book(lookup, sequence);
            let book = Book::read(&mut Bits::new(&bytes), &mut 10000).unwrap();
            let values = book
                .vector(&mut Bits::new(&[code]))
                .unwrap()
                .collect::<Vec<_>>();
            assert_eq!(values, expected);
            for length in 0..bytes.len() {
                assert!(Book::read(&mut Bits::new(&bytes[..length]), &mut 10000).is_err());
            }
        }
    }

    #[test]
    fn every_part_of_a_book_is_charged_to_the_budget() {
        // Four entries, a seven-node tree with its two spare nodes, and either
        // two lattice values or eight explicit ones.
        for (lookup, values) in [(1, 2), (2, 8)] {
            let bytes = vector_book(lookup, false);
            let exact = 4 + 9 * std::mem::size_of::<Node>() + 4 * values;
            let mut budget = exact;
            assert!(Book::read(&mut Bits::new(&bytes), &mut budget).is_ok());
            assert_eq!(budget, 0);
            assert!(Book::read(&mut Bits::new(&bytes), &mut (exact - 1)).is_err());
        }
    }

    #[test]
    fn reserved_lookup_tag_is_rejected_with_other_vector_fields_complete() {
        let legal = vector_book(2, false);
        let reserved = vector_book(3, false);
        assert!(Book::read(&mut Bits::new(&legal), &mut 10000).is_ok());
        assert!(Book::read(&mut Bits::new(&reserved), &mut 10000).is_err());
    }

    #[test]
    fn huffman_entries_use_leftmost_available_prefix_in_entry_order() {
        let (tree, single) = make_tree(&[2, 4, 4, 4, 4, 2, 3, 3]).unwrap();
        assert!(single.is_none());
        for (symbol, (value, length)) in [
            (0, 2),
            (2, 4),
            (10, 4),
            (6, 4),
            (14, 4),
            (1, 2),
            (3, 3),
            (7, 3),
        ]
        .into_iter()
        .enumerate()
        {
            let mut node = 0;
            for bit in 0..length {
                node = tree[node].branches[value >> bit & 1];
            }
            assert_eq!(tree[node].symbol, symbol);
        }
        assert!(make_tree(&[1, 1, 1]).is_err());
        assert!(make_tree(&[2, 2]).is_err());
        assert!(make_tree(&[0, 2]).is_err());
        assert_eq!(make_tree(&[0, 1]).unwrap().1, Some(1));
    }

    #[test]
    fn huffman_tree_heap_capacity_stays_within_the_prepaid_node_bound() {
        // A valid five-symbol tree has nine nodes. Growing from one node used
        // capacity 16, although Book::read charged only 2*5+1 = 11 nodes.
        let lengths = [2, 2, 2, 3, 3];
        let (tree, single) = make_tree(&lengths).unwrap();
        assert!(single.is_none());
        assert_eq!(tree.len(), 9);
        assert!(tree.capacity() <= lengths.len() * 2 + 1);
        assert!(make_tree(&[32, 32]).is_err());
    }

    #[test]
    fn complete_depth_32_book_preserves_all_symbols_at_the_full_frontier() {
        let lengths = [32u8, 32]
            .into_iter()
            .chain((1u8..32).rev())
            .collect::<Vec<_>>();
        let mut writer = BitWriter::default();
        writer.put(0x564342, 24);
        writer.put(1, 16);
        writer.put(lengths.len() as u32, 24);
        writer.put(0, 1);
        writer.put(0, 1);
        for &length in &lengths {
            writer.put(u32::from(length) - 1, 5);
        }
        writer.put(0, 4);
        let book = Book::read(&mut Bits::new(&writer.bytes), &mut 100000).unwrap();
        assert_eq!(book.tree.len(), 65);
        assert!(book.tree.capacity() <= lengths.len() * 2 + 1);
        for (symbol, word) in std::iter::once(0u32)
            .chain((0..32).rev().map(|shift| 1u32 << shift))
            .enumerate()
        {
            let bytes = word.to_le_bytes();
            let mut bits = Bits::new(&bytes);
            assert_eq!(book.scalar(&mut bits).unwrap(), symbol);
            assert_eq!(bits.remaining(), 32 - usize::from(lengths[symbol]));
        }
    }

    #[test]
    fn lattice_lookup_size_uses_exact_integer_powers() {
        assert_eq!(lookup1_values(64, 3), 4);
        assert_eq!(lookup1_values(63, 3), 3);
        assert_eq!(lookup1_values(81, 4), 3);
        assert_eq!(lookup1_values(16_777_215, 65_535), 1);
        assert_eq!(unpack_float((788 << 21) | 13), 13.0);
        assert_eq!(unpack_float(0x8000_0000 | (787 << 21) | 7), -3.5);
    }
}
