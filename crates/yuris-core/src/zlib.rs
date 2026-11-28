//! Zlib and DEFLATE decoding for YPF ([RFC 1950](https://www.rfc-editor.org/rfc/rfc1950)
//! and [RFC 1951](https://www.rfc-editor.org/rfc/rfc1951)).

use std::fmt;
use std::io::{self, Read, Write};

const WINDOW: usize = 32_768;
const ADLER_MODULUS: u32 = 65_521;

#[derive(Debug)]
pub enum Error {
    Input(io::Error),
    Output(io::Error),
    InvalidHeader,
    PresetDictionary,
    Deflate(&'static str),
    OutputSize { expected: u64, actual: u64 },
    Adler32 { expected: u32, actual: u32 },
    TrailingData,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(error) => write!(f, "reading zlib stream: {error}"),
            Self::Output(error) => write!(f, "writing zlib output: {error}"),
            Self::InvalidHeader => f.write_str("invalid zlib header"),
            Self::PresetDictionary => f.write_str("unsupported zlib preset dictionary"),
            Self::Deflate(reason) => write!(f, "invalid DEFLATE stream ({reason})"),
            Self::OutputSize { expected, actual } => {
                write!(f, "expected {expected} decoded bytes, reached {actual}")
            }
            Self::Adler32 { expected, actual } => {
                write!(f, "zlib Adler-32 mismatch ({expected:08x} != {actual:08x})")
            }
            Self::TrailingData => f.write_str("trailing bytes after zlib stream"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Input(error) | Self::Output(error) => Some(error),
            _ => None,
        }
    }
}

pub(crate) fn inflate(
    mut input: impl Read,
    output: &mut impl Write,
    expected_size: u32,
) -> Result<(), Error> {
    let mut header = [0; 2];
    input.read_exact(&mut header).map_err(Error::Input)?;
    let [method, flags] = header;
    let window_bits = method >> 4;
    if method & 0x0f != 8 || window_bits > 7 || !u16::from_be_bytes(header).is_multiple_of(31) {
        return Err(Error::InvalidHeader);
    }
    if flags & 0x20 != 0 {
        return Err(Error::PresetDictionary);
    }
    let window_size = 1usize << (window_bits + 8);
    let mut bits = Bits {
        input,
        pending: 0,
        available: 0,
    };
    let mut output = Output {
        writer: output,
        ring: [0; WINDOW],
        written: 0,
        expected: u64::from(expected_size),
        adler_a: 1,
        adler_b: 0,
    };
    let mut fixed = None;
    loop {
        let last = bits.read(1)? != 0;
        match bits.read(2)? {
            0 => {
                bits.align();
                let len = bits.read(16)?;
                if bits.read(16)? != !len {
                    return Err(Error::Deflate("invalid stored block length"));
                }
                for _ in 0..len {
                    output.push(bits.read(8)? as u8)?;
                }
            }
            1 => {
                let (literals, distances) = match &fixed {
                    Some(tables) => tables,
                    None => {
                        let mut lengths = [8; 288];
                        lengths[144..256].fill(9);
                        lengths[256..280].fill(7);
                        fixed.insert((
                            Huffman::new(&lengths, Tree::Literals)?,
                            Huffman::new(&[5; 32], Tree::Distances)?,
                        ))
                    }
                };
                decode_codes(&mut bits, &mut output, literals, distances, window_size)?;
            }
            2 => {
                let (literals, distances) = dynamic_trees(&mut bits)?;
                decode_codes(&mut bits, &mut output, &literals, &distances, window_size)?;
            }
            _ => return Err(Error::Deflate("reserved block type")),
        }
        if last {
            break;
        }
    }
    bits.align();
    let mut trailer = [0; 4];
    bits.input.read_exact(&mut trailer).map_err(Error::Input)?;
    output.finish(u32::from_be_bytes(trailer))
}

struct Bits<R> {
    input: R,
    pending: u32,
    available: u8,
}

impl<R: Read> Bits<R> {
    fn read(&mut self, count: u8) -> Result<u16, Error> {
        while self.available < count {
            let mut byte = [0];
            self.input.read_exact(&mut byte).map_err(Error::Input)?;
            self.pending |= u32::from(byte[0]) << self.available;
            self.available += 8;
        }
        let value = self.pending & ((1 << count) - 1);
        self.pending >>= count;
        self.available -= count;
        Ok(value as u16)
    }

    fn align(&mut self) {
        self.pending = 0;
        self.available = 0;
    }
}

#[derive(PartialEq, Eq)]
enum Tree {
    CodeLengths,
    Literals,
    Distances,
}

struct Huffman {
    counts: [usize; 16],
    symbols: [u16; 288],
    max_length: usize,
}

impl Huffman {
    fn new(lengths: &[u8], tree: Tree) -> Result<Self, Error> {
        #[cfg(test)]
        if tree == Tree::Literals && lengths.len() == 288 {
            tests::FIXED_TREE_BUILDS.with(|count| count.set(count.get() + 1));
        }

        let mut counts = [0; 16];
        let mut max_length = 0;
        for &length in lengths {
            let length = usize::from(length);
            if length != 0 {
                counts[length] += 1;
                max_length = max_length.max(length);
            }
        }
        let mut unused = 1;
        for &count in &counts[1..] {
            unused = (unused * 2usize)
                .checked_sub(count)
                .ok_or(Error::Deflate("oversubscribed Huffman tree"))?;
        }
        let allowed_incomplete = (max_length == 0 && tree == Tree::Distances)
            || (max_length == 1 && tree != Tree::CodeLengths);
        if unused != 0 && !allowed_incomplete {
            return Err(Error::Deflate("incomplete Huffman tree"));
        }
        let mut next = [0; 16];
        for length in 1..next.len() {
            next[length] = next[length - 1] + counts[length - 1];
        }
        let mut symbols = [0; 288];
        for (symbol, &length) in lengths.iter().enumerate() {
            let length = usize::from(length);
            if length != 0 {
                symbols[next[length]] = symbol as u16;
                next[length] += 1;
            }
        }
        Ok(Self {
            counts,
            symbols,
            max_length,
        })
    }

    fn decode(&self, bits: &mut Bits<impl Read>) -> Result<u16, Error> {
        let mut code = 0;
        let mut first = 0;
        let mut offset = 0;
        for length in 1..=self.max_length {
            code = (code << 1) | usize::from(bits.read(1)?);
            let count = self.counts[length];
            if (first..first + count).contains(&code) {
                return Ok(self.symbols[offset + (code - first)]);
            }
            first = (first + count) << 1;
            offset += count;
        }
        Err(Error::Deflate("invalid Huffman code"))
    }
}

fn dynamic_trees(bits: &mut Bits<impl Read>) -> Result<(Huffman, Huffman), Error> {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let literal_count = usize::from(bits.read(5)?) + 257;
    let distance_count = usize::from(bits.read(5)?) + 1;
    let code_count = usize::from(bits.read(4)?) + 4;
    if literal_count > 286 || distance_count > 30 {
        return Err(Error::Deflate("too many literal/length or distance codes"));
    }

    let mut code_lengths = [0; 19];
    for &symbol in &ORDER[..code_count] {
        code_lengths[symbol] = bits.read(3)? as u8;
    }
    let codes = Huffman::new(&code_lengths, Tree::CodeLengths)?;

    let mut lengths = [0; 286 + 30];
    let lengths = &mut lengths[..literal_count + distance_count];
    let mut pos = 0;
    while pos < lengths.len() {
        let (length, count) = match codes.decode(bits)? {
            length @ 0..=15 => (length as u8, 1),
            16 if pos != 0 => (lengths[pos - 1], usize::from(bits.read(2)?) + 3),
            17 => (0, usize::from(bits.read(3)?) + 3),
            18 => (0, usize::from(bits.read(7)?) + 11),
            _ => return Err(Error::Deflate("invalid code length repeat")),
        };
        lengths
            .get_mut(pos..pos + count)
            .ok_or(Error::Deflate("code length repeat exceeds tree size"))?
            .fill(length);
        pos += count;
    }
    if lengths[256] == 0 {
        return Err(Error::Deflate("missing end-of-block code"));
    }
    let (literals, distances) = lengths.split_at(literal_count);
    Ok((
        Huffman::new(literals, Tree::Literals)?,
        Huffman::new(distances, Tree::Distances)?,
    ))
}

fn decode_codes(
    bits: &mut Bits<impl Read>,
    output: &mut Output<'_, impl Write>,
    literals: &Huffman,
    distances: &Huffman,
    window_size: usize,
) -> Result<(), Error> {
    // RFC 1951 §3.2.5. Reserved symbols have no table entry.
    const LENGTH_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LENGTH_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DISTANCE_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    loop {
        match literals.decode(bits)? {
            literal @ 0..=255 => output.push(literal as u8)?,
            256 => return Ok(()),
            symbol @ 257..=285 => {
                let index = usize::from(symbol - 257);
                let length = LENGTH_BASE[index] + bits.read(LENGTH_EXTRA[index])?;
                let symbol = distances.decode(bits)?;
                let base = *DISTANCE_BASE
                    .get(usize::from(symbol))
                    .ok_or(Error::Deflate("reserved distance code"))?;
                let extra = if symbol < 4 {
                    0
                } else {
                    (symbol / 2 - 1) as u8
                };
                let distance = usize::from(base + bits.read(extra)?);
                if distance > window_size || distance as u64 > output.written {
                    return Err(Error::Deflate("distance exceeds available history"));
                }
                for _ in 0..length {
                    let index = ((output.written - distance as u64) % WINDOW as u64) as usize;
                    output.push(output.ring[index])?;
                }
            }
            _ => return Err(Error::Deflate("reserved literal/length code")),
        }
    }
}

struct Output<'a, W> {
    writer: &'a mut W,
    ring: [u8; WINDOW],
    written: u64,
    expected: u64,
    adler_a: u32,
    adler_b: u32,
}

impl<W: Write> Output<'_, W> {
    fn push(&mut self, byte: u8) -> Result<(), Error> {
        if self.written == self.expected {
            return Err(Error::OutputSize {
                expected: self.expected,
                actual: self.written + 1,
            });
        }
        let position = (self.written % WINDOW as u64) as usize;
        self.ring[position] = byte;
        self.written += 1;
        self.adler_a = (self.adler_a + u32::from(byte)) % ADLER_MODULUS;
        self.adler_b = (self.adler_b + self.adler_a) % ADLER_MODULUS;
        if position + 1 == WINDOW {
            self.writer.write_all(&self.ring).map_err(Error::Output)?;
        }
        Ok(())
    }

    fn finish(self, expected_adler: u32) -> Result<(), Error> {
        if self.written != self.expected {
            return Err(Error::OutputSize {
                expected: self.expected,
                actual: self.written,
            });
        }
        let actual = (self.adler_b << 16) | self.adler_a;
        if actual != expected_adler {
            return Err(Error::Adler32 {
                expected: expected_adler,
                actual,
            });
        }
        let tail = (self.written % WINDOW as u64) as usize;
        self.writer
            .write_all(&self.ring[..tail])
            .map_err(Error::Output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        pub(super) static FIXED_TREE_BUILDS: Cell<usize> = const { Cell::new(0) };
    }

    fn check(packed: &[u8], expected: &[u8]) {
        let mut output = Vec::new();
        inflate(packed, &mut output, expected.len() as u32).unwrap();
        assert_eq!(output, expected);
    }

    #[test]
    fn handles_stored_block() {
        // zlib.compress(b"hello YPF", 0).
        let packed = b"\x78\x01\x01\x09\x00\xf6\xffhello YPF\x10\xf1\x03\x24";
        check(packed, b"hello YPF");
    }

    #[test]
    fn reuses_fixed_trees_across_blocks() {
        // Four non-final and one final fixed blocks, each with an EOB symbol.
        let packed = b"\x78\x01\x02\x08\x20\x80\x00\x03\x00\x00\x00\x00\x01";
        FIXED_TREE_BUILDS.set(0);
        check(packed, b"");
        assert_eq!(FIXED_TREE_BUILDS.get(), 1);
    }

    #[test]
    fn handles_nonfinal_blocks_and_alignment() {
        // zlib with Z_SYNC_FLUSH between the first and second strings.
        let packed = b"\x78\x01\x4a\xcb\x2c\x2a\x2e\x49\x83\x13\x00\x00\x00\x00\xff\xff\
            \x2b\x4e\x4d\xce\xcf\x4b\xc1\x24\x01\x4b\x44\x10\x69";
        check(packed, b"firstfirstfirstsecondsecondsecondsecond");
    }

    #[test]
    fn handles_dynamic_codes_and_history_wraparound() {
        // zlib.compress(b"canonical huffman block " * 1600, 9).
        let packed = [
            0x78, 0xda, 0xed, 0xc8, 0xc1, 0x09, 0x80, 0x30, 0x0c, 0x00, 0xc0, 0x55, 0xb2, 0x5a,
            0x0c, 0x94, 0x8a, 0x35, 0x7d, 0x75, 0x7f, 0xe7, 0x10, 0xee, 0x9e, 0x57, 0xd9, 0xbb,
            0xef, 0xca, 0x15, 0xf3, 0x8c, 0xf1, 0x66, 0xc7, 0xb5, 0x76, 0x3d, 0x51, 0xde, 0x7b,
            0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xef, 0xbd, 0xf7, 0xde,
            0x7b, 0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xef, 0xbd, 0xf7,
            0xde, 0x7b, 0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xef, 0xbd,
            0xf7, 0xde, 0x7b, 0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xef,
            0xbd, 0xf7, 0xde, 0x7b, 0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xef, 0xbd, 0xf7, 0xde, 0x7b,
            0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xef, 0xbd, 0xf7, 0xde,
            0x7b, 0xef, 0xbd, 0xf7, 0xde, 0x7b, 0xff, 0xf3, 0xff, 0x00, 0x5b, 0x4b, 0x11, 0x49,
        ];
        assert_eq!((packed[2] >> 1) & 3, 2);
        check(&packed, &b"canonical huffman block ".repeat(1600));
    }

    #[test]
    fn rejects_invalid_blocks_and_history() {
        assert!(matches!(
            inflate(b"\x78\x01\x07".as_slice(), &mut io::sink(), 0),
            Err(Error::Deflate("reserved block type")),
        ));
        assert!(matches!(
            inflate(
                b"\x78\x01\x01\x01\x00\x00\x00".as_slice(),
                &mut io::sink(),
                0
            ),
            Err(Error::Deflate("invalid stored block length")),
        ));
        // Fixed length symbol 257 followed by distance symbol 0 and no history.
        assert!(matches!(
            inflate(b"\x78\x01\x03\x02\x00".as_slice(), &mut io::sink(), 3),
            Err(Error::Deflate("distance exceeds available history")),
        ));
        assert!(matches!(
            inflate(b"\x78\x20".as_slice(), &mut io::sink(), 0),
            Err(Error::PresetDictionary),
        ));
    }

    #[test]
    fn rejects_too_many_dynamic_distance_codes() {
        // 257 literal/length codes, 32 distance codes of length five, one 'A', then EOB.
        let packed = b"\x78\x01\x05\xdf\x01\x09\x00\x20\x00\x00\xa0\x6d\xfe\x3f\x65\
            \x55\x55\x55\x55\x55\x55\x55\x95\x00\x42\x00\x42";
        assert!(matches!(
            inflate(packed.as_slice(), &mut io::sink(), 1),
            Err(Error::Deflate("too many literal/length or distance codes")),
        ));

        // The same literal block with a complete 30-symbol distance tree.
        let packed = b"\x78\x01\x05\xdd\x01\x0d\x00\x20\x08\x00\xb0\x6c\xef\x5f\xea\
            \xa0\xaa\xaa\xaa\xaa\xaa\xaa\x2a\x00\x42\x00\x42";
        check(packed, b"A");
    }

    #[test]
    fn checks_huffman_tree_completeness() {
        assert!(matches!(
            Huffman::new(&[1, 1, 1], Tree::Literals),
            Err(Error::Deflate("oversubscribed Huffman tree"))
        ));
        assert!(matches!(
            Huffman::new(&[1], Tree::CodeLengths),
            Err(Error::Deflate("incomplete Huffman tree"))
        ));
        assert!(Huffman::new(&[1], Tree::Literals).is_ok());
        assert!(Huffman::new(&[0], Tree::Distances).is_ok());
    }
}
