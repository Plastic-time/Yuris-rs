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
    clear_armed: bool,
}

impl WordBuffer {
    pub(super) fn check_expression_space(&self, length: usize) -> Result<(), Fault> {
        if length >= WORD_LIMIT - self.text.len() {
            return Err(Fault::Invalid("text expression buffer limit"));
        }
        Ok(())
    }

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
            let double = native::lead(byte);
            if double {
                bytes.next();
            }
            self.flags.push(if double { b'2' } else { b'1' });
        }
        Ok(())
    }

    pub(super) fn control(&mut self, flag: u8) -> Result<(), Fault> {
        if !matches!(flag, b'R' | b'P' | b'r' | b'p' | b'C') {
            return Err(Fault::Invalid("WORD control flag"));
        }
        if self.flags.len() >= WORD_LIMIT {
            return Err(Fault::Invalid("WORD flags limit"));
        }
        self.flags.try_reserve(1).map_err(Fault::Allocation)?;
        self.flags.push(flag);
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
        self.clear_armed = false;
    }

    pub(super) fn arm_clear(&mut self) {
        self.clear_armed = true;
    }

    pub(super) fn clear_if_armed(&mut self) -> bool {
        if self.clear_armed {
            self.clear();
            true
        } else {
            false
        }
    }
}

/// Expression output keeps CP932 pairs, but substitutes a space for every
/// other byte outside printable ASCII. Compiled WORD records stay raw.
pub fn normalize_expression(bytes: &[u8]) -> Result<Cow<'_, [u8]>, Fault> {
    let mut copy: Option<Vec<u8>> = None;
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if native::lead(byte) {
            index += 2;
            continue;
        }
        if !(0x20..0x7f).contains(&byte) {
            let out = match &mut copy {
                Some(out) => out,
                None => {
                    let mut out = Vec::new();
                    out.try_reserve_exact(bytes.len())
                        .map_err(Fault::Allocation)?;
                    out.extend_from_slice(bytes);
                    copy.insert(out)
                }
            };
            out[index] = b' ';
        }
        index += 1;
    }
    Ok(match copy {
        Some(copy) => Cow::Owned(copy),
        None => Cow::Borrowed(bytes),
    })
}

pub(super) fn expression_output(bytes: &[u8], version: u32) -> Result<Cow<'_, [u8]>, Fault> {
    let normalized = normalize_expression(bytes)?;
    if version != 247 {
        return Ok(normalized);
    }
    let mut index = 0;
    while index < bytes.len() {
        index += if native::lead(bytes[index]) { 2 } else { 1 };
    }
    if index == bytes.len() {
        return Ok(normalized);
    }
    // 247 copies a lead byte together with the formatter's terminating NUL.
    // strlen excludes that NUL, but the output cursor includes it.
    let mut output = Vec::new();
    output
        .try_reserve_exact(normalized.len() + 1)
        .map_err(Fault::Allocation)?;
    output.extend_from_slice(&normalized);
    output.push(0);
    Ok(Cow::Owned(output))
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
    fn flags_use_the_native_lead_table_even_without_a_trailing_byte() {
        let mut buffer = WordBuffer::default();
        buffer.append(b"A\x82\xa0\x82").unwrap();
        assert_eq!(buffer.read(false).unwrap().get(), b"A\x82\xa0\x82");
        assert_eq!(buffer.read(true).unwrap().get(), b"122");
    }

    #[test]
    fn controls_occupy_flags_without_inserting_text_bytes() {
        let mut buffer = WordBuffer::default();
        buffer.append(b"A").unwrap();
        buffer.control(b'R').unwrap();
        buffer.append(b"B").unwrap();
        buffer.finish(Bytes::Borrowed(b"story")).unwrap();
        assert_eq!(buffer.read(false).unwrap().get(), b"AB");
        assert_eq!(buffer.read(true).unwrap().get(), b"1R1E");
        buffer.resume(b"STORY");
        assert!(buffer.read(false).unwrap().get().is_empty());
        assert!(buffer.read(true).unwrap().get().is_empty());
    }

    #[test]
    fn controls_reserve_the_native_end_flag_and_reject_unknown_codes() {
        let mut buffer = WordBuffer::default();
        assert!(buffer.control(b'X').is_err());
        buffer.append(&vec![b'A'; WORD_LIMIT - 1]).unwrap();
        buffer.control(b'P').unwrap();
        assert!(buffer.control(b'C').is_err());
        buffer.finish(Bytes::Borrowed(b"story")).unwrap();
        assert_eq!(buffer.read(true).unwrap().get().len(), WORD_LIMIT + 1);
        assert_eq!(&buffer.read(true).unwrap().get()[WORD_LIMIT - 1..], b"PE");
    }

    #[test]
    fn legacy_clear_helper_only_clears_an_armed_stream() {
        let mut buffer = WordBuffer::default();
        buffer.append(b"A").unwrap();
        assert!(!buffer.clear_if_armed());
        assert_eq!(buffer.read(false).unwrap().get(), b"A");
        buffer.arm_clear();
        assert!(buffer.clear_if_armed());
        assert!(buffer.read(false).unwrap().get().is_empty());
        buffer.append(b"B").unwrap();
        assert!(!buffer.clear_if_armed());
        assert_eq!(buffer.read(false).unwrap().get(), b"B");
    }

    #[test]
    fn expression_output_replaces_single_byte_controls_without_touching_cp932_pairs() {
        assert_eq!(
            normalize_expression(b"A\t\x82\xa0\x7f\xa6\xef\xf0\xfc")
                .unwrap()
                .as_ref(),
            b"A \x82\xa0  \xef\xf0\xfc"
        );
        assert_eq!(
            normalize_expression(b"\x82\x00\x80").unwrap().as_ref(),
            b"\x82\x00 "
        );
        assert!(matches!(
            normalize_expression(b" ~\xef\xf2\xef\xf3").unwrap(),
            Cow::Borrowed(_)
        ));
        let mut compiled = WordBuffer::default();
        compiled.append(b"\t\x7f\xa6").unwrap();
        assert_eq!(compiled.read(false).unwrap().get(), b"\t\x7f\xa6");
    }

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
    #[test]
    fn word_limits_are_absolute_and_count_control_only_streams() {
        let mut bytes = WordBuffer::default();
        bytes.append(&vec![b'A'; 8190]).unwrap();
        bytes.finish(Bytes::Borrowed(b"story")).unwrap();
        assert_eq!(bytes.read(true).unwrap().get().len(), 8191);
        let mut too_many = WordBuffer::default();
        assert!(too_many.append(&vec![b'A'; 8191]).is_err());

        let mut controls = WordBuffer::default();
        for _ in 0..8190 {
            controls.control(b'R').unwrap();
        }
        controls.finish(Bytes::Borrowed(b"story")).unwrap();
        assert!(controls.append(b"A").is_err());
        assert!(controls.read(false).unwrap().get().is_empty());
    }

    #[test]
    fn a_different_task_cannot_resume_the_word_producer() {
        let mut buffer = WordBuffer::default();
        buffer.append(b"A").unwrap();
        buffer.finish(Bytes::Borrowed(b"story")).unwrap();
        buffer.resume(b"renderer");
        assert_eq!(buffer.read(false).unwrap().get(), b"A");
        assert_eq!(buffer.read(true).unwrap().get(), b"1E");
        buffer.resume(b"STORY");
        assert!(buffer.read(false).unwrap().get().is_empty());
        assert!(buffer.read(true).unwrap().get().is_empty());
    }

    #[test]
    fn printable_controls_cannot_start_in_a_cp932_trailing_byte() {
        // 82 EF and F0 40 are complete CP932 pairs; only the final EF F2
        // is a compiled display control.
        assert_eq!(
            printable(b"\x82\xef\xf0\x40\xef\xf2").unwrap().as_ref(),
            b"\x82\xef\xf0\x40"
        );
    }
}
