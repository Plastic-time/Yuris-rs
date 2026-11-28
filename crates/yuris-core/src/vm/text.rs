use std::borrow::Cow;

use super::Fault;
use super::native;
use super::value::Bytes;

// The 247 engine keeps one 0x2000-byte buffer for each stream and
// leaves room for an end flag and a terminator.
const WORD_LIMIT: usize = 0x1ffe;

#[derive(Default)]
pub(super) struct WordBuffer {
    text: Vec<u8>,
    flags: Vec<u8>,
    producer: Option<Bytes<'static>>,
}

impl WordBuffer {
    pub(super) fn append(&mut self, text: &[u8]) -> Result<(), Fault> {
        if text.len() > WORD_LIMIT - self.text.len()
            || text.len() > WORD_LIMIT - self.flags.len().min(WORD_LIMIT)
        {
            return Err(Fault::Invalid("WORD buffer limit"));
        }
        self.text
            .try_reserve(text.len())
            .map_err(Fault::Allocation)?;
        self.flags
            .try_reserve(text.len())
            .map_err(Fault::Allocation)?;
        self.text.extend_from_slice(text);
        let mut bytes = text.iter();
        while let Some(&byte) = bytes.next() {
            let double = matches!(byte, 0x81..=0x9f | 0xe0..=0xfc) && bytes.next().is_some();
            self.flags.push(if double { b'2' } else { b'1' });
        }
        Ok(())
    }

    pub(super) fn read(&self, flags: bool) -> Result<Bytes<'static>, Fault> {
        let bytes = if flags { &self.flags } else { &self.text };
        if bytes.is_empty() {
            Ok(Bytes::Borrowed(b""))
        } else {
            native::copy(bytes)
        }
    }

    pub(super) fn finish(&mut self, producer: Bytes<'static>) -> Result<(), Fault> {
        if self.flags.len() > WORD_LIMIT {
            return Err(Fault::Invalid("WORD flags limit"));
        }
        self.flags.try_reserve(1).map_err(Fault::Allocation)?;
        self.flags.push(b'E');
        self.producer = Some(producer);
        Ok(())
    }

    pub(super) fn resume(&mut self, task: &[u8]) {
        if self
            .producer
            .as_ref()
            .is_some_and(|p| p.get().eq_ignore_ascii_case(task))
        {
            self.clear();
        }
    }

    pub(super) fn clear(&mut self) {
        self.producer = None;
        self.text.clear();
        self.flags.clear();
    }
}

/// The bytecode can construct display controls through the byte-character table.
pub(super) fn printable(bytes: &[u8]) -> Result<Cow<'_, [u8]>, Fault> {
    let mut copy = None;
    let mut i = 0;
    let mut start = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if matches!((byte, bytes.get(i + 1)), (0xef, Some(0xf0 | 0xf2 | 0xf3))) {
            let out = match &mut copy {
                Some(out) => out,
                None => {
                    let mut out = Vec::new();
                    out.try_reserve_exact(bytes.len())
                        .map_err(Fault::Allocation)?;
                    copy.insert(out)
                }
            };
            out.extend_from_slice(&bytes[start..i]);
            i += 2;
            start = i;
        } else if matches!(byte, 0x81..=0x9f | 0xe0..=0xfc) && i + 1 < bytes.len() {
            i += 2;
        } else {
            i += 1;
        }
    }
    Ok(match copy {
        Some(mut out) => {
            out.extend_from_slice(&bytes[start..]);
            Cow::Owned(out)
        }
        None => Cow::Borrowed(bytes),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_printable_bytes_around_compiled_controls() {
        assert_eq!(
            printable(b"\x82\xa0\xef\xf3A\xef\xf0\x82\xa2")
                .unwrap()
                .as_ref(),
            b"\x82\xa0A\x82\xa2"
        );
        assert!(printable(b"\xef\xf0").unwrap().is_empty());
    }
}
