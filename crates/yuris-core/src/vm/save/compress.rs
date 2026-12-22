//! Compressed save streams. Both writers share one greedy match search.

const HASH_BITS: u32 = 15;
const SHORTEST: usize = 4;

/// Calls `emit` with literal bytes and the `(length, distance)` copy after them.
/// The last call has no copy.
fn matches(
    input: &[u8],
    window: usize,
    longest: usize,
    mut emit: impl FnMut(&[u8], Option<(usize, usize)>),
) {
    // Entries are positions plus one, so zero means unused.
    let mut table = vec![0u32; 1 << HASH_BITS];
    let word =
        |at: usize| u32::from_le_bytes([input[at], input[at + 1], input[at + 2], input[at + 3]]);
    let (mut at, mut literal) = (0, 0);
    while at + SHORTEST <= input.len() {
        let slot = (word(at).wrapping_mul(0x9e37_79b1) >> (u32::BITS - HASH_BITS)) as usize;
        let previous = std::mem::replace(&mut table[slot], at as u32 + 1) as usize;
        if previous == 0 || at + 1 - previous > window || word(previous - 1) != word(at) {
            // Step faster through data without matches.
            at += 1 + (at - literal) / 64;
            continue;
        }
        let distance = at + 1 - previous;
        let limit = longest.min(input.len() - at);
        let length = SHORTEST
            + (SHORTEST..limit)
                .take_while(|&n| input[at + n] == input[at + n - distance])
                .count();
        emit(&input[literal..at], Some((length, distance)));
        at += length;
        literal = at;
    }
    emit(&input[literal..], None);
}

/// Appends the tags of a Snappy stream, without the length prefix.
pub(super) fn snappy(input: &[u8], output: &mut Vec<u8>) {
    matches(input, usize::from(u16::MAX), 64, |literal, copy| {
        if !literal.is_empty() {
            snappy_literal(literal, output);
        }
        if let Some((length, distance)) = copy {
            output.push(((length - 1) << 2) as u8 | 2);
            output.extend_from_slice(&(distance as u16).to_le_bytes());
        }
    });
}

/// Appends one nonempty literal tag and its bytes.
pub(super) fn snappy_literal(bytes: &[u8], output: &mut Vec<u8>) {
    let length = bytes.len() as u32 - 1;
    if length < 60 {
        output.push((length << 2) as u8);
    } else {
        let width = ((u32::BITS - length.leading_zeros()).div_ceil(8)) as usize;
        output.push(((59 + width) << 2) as u8);
        output.extend_from_slice(&length.to_le_bytes()[..width]);
    }
    output.extend_from_slice(bytes);
}

struct Bits<'a> {
    output: &'a mut Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits<'_> {
    /// Extra bits and headers start with the lowest bit.
    fn put(&mut self, value: u32, count: u32) {
        self.held |= u64::from(value) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.output.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    /// Huffman codes start with the highest bit.
    fn code(&mut self, code: u32, count: u32) {
        self.put(code.reverse_bits() >> (u32::BITS - count), count);
    }

    /// Fixed literal and length codes of RFC 1951 section 3.2.6.
    fn symbol(&mut self, symbol: u32) {
        match symbol {
            0..=143 => self.code(0x30 + symbol, 8),
            144..=255 => self.code(0x190 + symbol - 144, 9),
            256..=279 => self.code(symbol - 256, 7),
            _ => self.code(0xc0 + symbol - 280, 8),
        }
    }

    fn copy(&mut self, length: usize, distance: usize) {
        if length == 258 {
            self.symbol(285);
        } else {
            let (code, extra, rest) = bucket(length as u32 - 3, 4);
            self.symbol(257 + code);
            self.put(rest, extra);
        }
        let (code, extra, rest) = bucket(distance as u32 - 1, 2);
        self.code(code, 5);
        self.put(rest, extra);
    }
}

/// Splits a value into its DEFLATE code, extra bit count and extra bits.
/// `steps` codes share each extra bit count.
fn bucket(value: u32, steps: u32) -> (u32, u32, u32) {
    if value < 2 * steps {
        return (value, 0, 0);
    }
    let extra = value.ilog2() - steps.ilog2();
    let code = extra * steps + (value >> extra);
    (code, extra, value & ((1 << extra) - 1))
}

/// Appends one final DEFLATE block with the fixed codes.
pub(super) fn deflate(input: &[u8], output: &mut Vec<u8>) {
    let mut bits = Bits {
        output,
        held: 0,
        count: 0,
    };
    bits.put(0b011, 3);
    matches(input, 32_768, 258, |literal, copy| {
        for &byte in literal {
            bits.symbol(u32::from(byte));
        }
        if let Some((length, distance)) = copy {
            bits.copy(length, distance);
        }
    });
    bits.symbol(256);
    bits.put(0, 7);
}

#[cfg(test)]
mod tests {
    use super::bucket;

    #[test]
    fn deflate_buckets_match_the_rfc_tables() {
        // (length, code, extra bits) and (distance, code, extra bits), RFC 1951 section 3.2.5.
        for (length, code, extra) in [
            (3, 257, 0),
            (10, 264, 0),
            (11, 265, 1),
            (18, 268, 1),
            (19, 269, 2),
            (115, 280, 4),
            (131, 281, 5),
            (257, 284, 5),
        ] {
            let found = bucket(length - 3, 4);
            assert_eq!((257 + found.0, found.1), (code, extra), "length {length}");
        }
        for (distance, code, extra) in [
            (1, 0, 0),
            (4, 3, 0),
            (5, 4, 1),
            (9, 6, 2),
            (24_577, 29, 13),
            (32_768, 29, 13),
        ] {
            let found = bucket(distance - 1, 2);
            assert_eq!((found.0, found.1), (code, extra), "distance {distance}");
        }
    }
}
