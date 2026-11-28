use std::borrow::Cow;

use super::Fault;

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
