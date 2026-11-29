#[derive(Debug)]
pub(super) enum Error {
    End,
    Invalid(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::End => f.write_str("truncated Vorbis packet"),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}

pub(super) type Result<T> = std::result::Result<T, Error>;

pub(super) struct Bits<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Bits<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.bytes.len() * 8 - self.position
    }

    pub fn peek(&self, count: u32) -> Result<u32> {
        if count > 32 {
            return Err(Error::Invalid("Vorbis bit width exceeds 32"));
        }
        if count == 0 {
            return Ok(0);
        }
        if count as usize > self.remaining() {
            return Err(Error::End);
        }
        let byte = self.position / 8;
        let shift = self.position % 8;
        let width = (shift + count as usize).div_ceil(8);
        let mut value = 0u64;
        for index in 0..width {
            value |= u64::from(self.bytes[byte + index]) << (index * 8);
        }
        Ok(((value >> shift) & ((1u64 << count) - 1)) as u32)
    }

    pub fn consume(&mut self, count: u32) {
        self.position += count as usize;
    }

    pub fn read(&mut self, count: u32) -> Result<u32> {
        let value = self.peek(count)?;
        self.consume(count);
        Ok(value)
    }

    pub fn read64(&mut self, count: u32) -> Result<u64> {
        if count > 64 {
            return Err(Error::Invalid("Vorbis bit width exceeds 64"));
        }
        if count <= 32 {
            return self.read(count).map(u64::from);
        }
        let low = u64::from(self.read(32)?);
        Ok(low | (u64::from(self.read(count - 32)?) << 32))
    }

    pub fn flag(&mut self) -> Result<bool> {
        Ok(self.read(1)? != 0)
    }
}

pub(super) fn ilog(value: usize) -> u32 {
    usize::BITS - value.leading_zeros()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lsb_first_across_byte_boundaries_and_zero_bits() {
        let mut bits = Bits::new(&[0x95, 0xe3, 0x47, 0xa1, 0x39]);
        assert_eq!(bits.read(3).unwrap(), 5);
        assert_eq!(bits.read(0).unwrap(), 0);
        assert_eq!(bits.read(13).unwrap(), 0x1c72);
        assert_eq!(bits.read(24).unwrap(), 0x39a147);
        assert!(matches!(bits.read(1), Err(Error::End)));
        let bytes = 0xfedc_ba98_7654_3210u64.to_le_bytes();
        assert_eq!(Bits::new(&bytes).read64(64).unwrap(), 0xfedc_ba98_7654_3210);
        assert_eq!(Bits::new(&bytes).read64(48).unwrap(), 0x0000_ba98_7654_3210);
        assert!(Bits::new(&bytes).read64(65).is_err());
        assert!(Bits::new(&bytes).read(33).is_err());
    }

    #[test]
    fn integer_log_is_the_number_of_significant_bits() {
        assert_eq!(
            [0, 1, 2, 3, 7, 8, 255, 256].map(ilog),
            [0, 1, 2, 2, 3, 4, 8, 9]
        );
    }
}
