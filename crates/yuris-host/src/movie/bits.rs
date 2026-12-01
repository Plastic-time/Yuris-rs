use std::io;

#[derive(Clone, Copy)]
pub(super) struct Code {
    pub bits: u16,
    pub len: u8,
    pub value: i16,
}

impl Code {
    pub const fn new(bits: u16, len: u8, value: i16) -> Self {
        Self { bits, len, value }
    }
}

#[derive(Clone, Copy)]
struct Fast {
    value: i16,
    len: u8,
}

pub(super) struct Vlc {
    codes: &'static [Code],
    fast: [Fast; 1024],
}

impl Vlc {
    pub const fn new(codes: &'static [Code]) -> Self {
        let mut fast = [Fast { value: 0, len: 0 }; 1024];
        let mut i = 0;
        while i < codes.len() {
            let code = codes[i];
            if code.len <= 10 {
                let start = (code.bits as usize) << (10 - code.len);
                let end = start + (1 << (10 - code.len));
                let mut index = start;
                while index < end {
                    fast[index] = Fast {
                        value: code.value,
                        len: code.len,
                    };
                    index += 1;
                }
            }
            i += 1;
        }
        Self { codes, fast }
    }

    #[cfg(test)]
    pub fn codes(&self) -> &[Code] {
        self.codes
    }
}

pub(super) struct Bits<'a> {
    data: &'a [u8],
    offset: usize,
}

pub(super) fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("MPEG {reason}"))
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    pub fn position(&self) -> usize {
        self.offset
    }

    pub fn remaining(&self) -> usize {
        self.data.len() * 8 - self.offset
    }

    pub fn zero_tail(&self) -> bool {
        let start = self.offset / 8;
        let Some(&first) = self.data.get(start) else {
            return true;
        };
        let mask = ((1_u16 << (8 - self.offset % 8)) - 1) as u8;
        first & mask == 0 && self.data[start + 1..].iter().all(|&byte| byte == 0)
    }

    pub fn peek(&self, count: u8) -> io::Result<u32> {
        if count > 32 || usize::from(count) > self.remaining() {
            return Err(invalid("truncated bit field"));
        }
        let count = usize::from(count);
        if count == 0 {
            return Ok(0);
        }
        let start = self.offset / 8;
        let end = (self.offset + count).div_ceil(8);
        let mut word = 0_u64;
        for &byte in &self.data[start..end] {
            word = (word << 8) | u64::from(byte);
        }
        let shift = (end - start) * 8 - (self.offset % 8 + count);
        Ok(((word >> shift) & ((1_u64 << count) - 1)) as u32)
    }

    pub fn read(&mut self, count: u8) -> io::Result<u32> {
        let result = self.peek(count)?;
        self.offset += usize::from(count);
        Ok(result)
    }

    pub fn vlc(&mut self, table: &Vlc) -> io::Result<i16> {
        let available = self.remaining().min(16) as u8;
        let head = self.peek(available.min(10))? << (10 - available.min(10));
        let fast = table.fast[head as usize];
        if fast.len != 0 && fast.len <= available {
            self.offset += usize::from(fast.len);
            return Ok(fast.value);
        }
        let word = self.peek(available)?;
        for code in table.codes {
            if code.len > 10
                && code.len <= available
                && word >> (available - code.len) == u32::from(code.bits)
            {
                self.offset += usize::from(code.len);
                return Ok(code.value);
            }
        }
        Err(invalid(&format!(
            "invalid or truncated VLC at bit {} ({} entries, prefix {word:x})",
            self.position(),
            table.codes.len()
        )))
    }
}
