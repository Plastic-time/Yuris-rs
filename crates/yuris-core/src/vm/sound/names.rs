use super::super::{Fault, native::lead};

pub(super) fn directory(version: u32) -> &'static [u8] {
    if version == 247 { b"" } else { b"S0" }
}

pub(super) fn directory_slot(version: u32) -> u16 {
    match version {
        247 => 64,
        290 => 66,
        500 => 77,
        _ => 129,
    }
}

pub(super) fn bytes(source: &[u8]) -> Result<Vec<u8>, Fault> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(source.len())
        .map_err(Fault::Allocation)?;
    result.extend_from_slice(source);
    Ok(result)
}

/// The normalized path of an object. A group keeps its final separator, so a
/// leaf and a group with the same name are two objects.
pub(super) fn normalize(version: u32, input: &[u8], number: Option<i64>) -> Result<Vec<u8>, Fault> {
    let input = input.split(|&byte| byte == 0).next().unwrap_or_default();
    let mut input = bytes(input)?;
    if let Some(number) = number {
        let suffix = number.to_string();
        input
            .try_reserve(suffix.len() + 1)
            .map_err(Fault::Allocation)?;
        input.push(b'.');
        input.extend_from_slice(suffix.as_bytes());
    }
    if version > 290 && input.is_empty() {
        // These handlers read input[-1]. There is no defined native name.
        return Err(Fault::Invalid("empty modern sound ID"));
    }
    let mut position = 0;
    let mut slow = false;
    while let Some(&byte) = input.get(position) {
        if matches!(byte, b'.' | b':' | b'/') {
            slow = true;
        }
        position += if lead(byte) && position + 1 < input.len() {
            2
        } else {
            1
        };
    }
    let current = directory(version);
    let mut joined = Vec::new();
    joined
        .try_reserve_exact(
            current
                .len()
                .checked_add(input.len())
                .and_then(|n| n.checked_add(1))
                .ok_or(Fault::Invalid("sound ID length"))?,
        )
        .map_err(Fault::Allocation)?;
    if slow && input.first() == Some(&b':') {
        let offset = 1 + usize::from(input.get(1) == Some(&b'/'));
        joined.extend_from_slice(&input[offset..]);
    } else {
        joined.extend_from_slice(current);
        if !current.is_empty() {
            joined.push(b'/');
        }
        let skip = usize::from(slow && input.first() == Some(&b'/'));
        joined.extend_from_slice(&input[skip..]);
    }
    if slow {
        let mut output = Vec::new();
        output
            .try_reserve_exact(joined.len())
            .map_err(Fault::Allocation)?;
        // The native loop ends on the first byte without clearing it.
        let mut first = None;
        let mut position = 0;
        while position < joined.len() {
            while joined.get(position) == Some(&b'/') {
                output.push(b'/');
                position += 1;
            }
            let start = position;
            while let Some(&byte) = joined.get(position) {
                if byte == b'/' {
                    break;
                }
                if byte == b' ' {
                    return Err(Fault::Invalid("space in sound path"));
                }
                position += if lead(byte) && position + 1 < joined.len() {
                    2
                } else {
                    1
                };
            }
            if joined.get(position) == Some(&b'/') {
                position += 1;
            }
            let part = &joined[start..position];
            if part == b"../" {
                first = output.first().copied().or(first);
                let mut separators = 2;
                while !output.is_empty() {
                    let byte = output.pop();
                    if byte == Some(b'/') {
                        while output.last() == Some(&b'/') {
                            output.pop();
                        }
                        separators -= 1;
                        if separators == 0 {
                            output.push(b'/');
                            break;
                        }
                    }
                }
            } else if version == 247 || part != b"./" {
                output.extend_from_slice(part);
            }
        }
        if output.is_empty() {
            output.extend(first);
        }
        Ok(output)
    } else {
        Ok(joined)
    }
}

pub(super) fn is_group(name: &[u8]) -> bool {
    name.last() == Some(&b'/')
}

/// The groups that contain `name`, from the outermost inward.
pub(super) fn parents(name: &[u8]) -> impl Iterator<Item = &[u8]> {
    separators(name)
        .map(move |end| &name[..=end])
        .filter(move |parent| parent.len() < name.len())
}

fn separators(name: &[u8]) -> impl Iterator<Item = usize> + '_ {
    let mut position = 0;
    std::iter::from_fn(move || {
        while let Some(&byte) = name.get(position) {
            let index = position;
            position += if lead(byte) && position + 1 < name.len() {
                2
            } else {
                1
            };
            if byte == b'/' {
                return Some(index);
            }
        }
        None
    })
}
