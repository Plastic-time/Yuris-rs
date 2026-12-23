use std::borrow::Cow;

/// Resolves the explicit main-window prefix without changing the name bytes.
pub fn main_layer_name(name: &[u8]) -> &[u8] {
    if name
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b":/w0/"))
    {
        &name[5..]
    } else {
        name
    }
}

/// Canonical storage key for an already resolved layer name and number.
/// A zero number accepts an already resolved name. Only an exact nonzero
/// decimal suffix aliases a numbered key; the prefix keeps its byte encoding.
pub fn layer_key(name: &[u8], number: i64) -> (Cow<'_, [u8]>, i64) {
    if number != 0 && name.ends_with(b"/") {
        let mut key = name.to_vec();
        key.extend_from_slice(format!(".{number}").as_bytes());
        return (key.into(), 0);
    }
    if number == 0
        && let Some(dot) = name.iter().rposition(|&byte| byte == b'.')
        && !name[..dot].ends_with(b"/")
        && let suffix = &name[dot + 1..]
        // As the number is written: no sign for a positive one, no zeros.
        && let [b'1'..=b'9', ..] = suffix.strip_prefix(b"-").unwrap_or(suffix)
        && let Ok(suffix) = std::str::from_utf8(suffix)
        && let Ok(parsed) = suffix.parse::<i64>()
    {
        return (name[..dot].into(), parsed);
    }
    (name.into(), number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_numbers_key_main_window_alias_keeps_raw_name_bytes() {
        assert_eq!(main_layer_name(b":/W0/\x82\xa0.0"), b"\x82\xa0.0");
        assert_eq!(main_layer_name(b":/w0/Mixed.Name"), b"Mixed.Name");
        for name in [
            b"".as_slice(),
            b":",
            b":/",
            b":/w",
            b":/w0",
            b":/w1/x",
            b":/w00/x",
            b"x:/w0/x",
        ] {
            assert_eq!(main_layer_name(name), name);
        }
    }

    #[test]
    fn layer_numbers_key_resolved_names_keep_zero_and_exact_spelling() {
        for (name, base, number) in [
            (b"x".as_slice(), b"x".as_slice(), 0),
            (b"x.0", b"x.0", 0),
            (b"x.2", b"x", 2),
            (b"x.0.2", b"x.0", 2),
            (b"x.-9223372036854775808", b"x", i64::MIN),
            (b"x.00", b"x.00", 0),
            (b"x.+2", b"x.+2", 0),
            (b"x.02", b"x.02", 0),
            (b"x.-0", b"x.-0", 0),
            (b"x.9223372036854775808", b"x.9223372036854775808", 0),
        ] {
            assert_eq!(layer_key(name, 0), (base.into(), number), "{name:?}");
        }
    }

    #[test]
    fn layer_numbers_key_explicit_numbers_keep_the_base_and_group_boundary() {
        for (name, number, base, slot) in [
            (b"x".as_slice(), 2, b"x".as_slice(), 2),
            (b"x.0", 2, b"x.0", 2),
            (b"x", i64::MIN, b"x", i64::MIN),
            (b"g/", 0, b"g/", 0),
            (b"g/", 2, b"g/.2", 0),
            (b"g/", i64::MIN, b"g/.-9223372036854775808", 0),
            (b"g/.2", 0, b"g/.2", 0),
            (b"g/.0", 0, b"g/.0", 0),
        ] {
            assert_eq!(layer_key(name, number), (base.into(), slot));
        }
    }

    #[test]
    fn layer_numbers_key_preserves_raw_cp932_and_other_non_utf8_prefixes() {
        for prefix in [b"\x82\xa0".as_slice(), b"\x81\x5c", b"\xff\x80"] {
            assert!(std::str::from_utf8(prefix).is_err());
            assert_eq!(layer_key(prefix, 2), (prefix.into(), 2));
            let mut name = prefix.to_vec();
            name.extend_from_slice(b".2");
            assert_eq!(layer_key(&name, 0), (prefix.into(), 2));
            let mut zero = prefix.to_vec();
            zero.extend_from_slice(b".0");
            assert_eq!(layer_key(&zero, 0), (zero.as_slice().into(), 0));
        }
    }
}
