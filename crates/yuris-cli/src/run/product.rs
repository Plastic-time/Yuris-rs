//! Recognize known engine routines in PE32 code without loading it.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

const MAX_IMAGE_SIZE: u64 = 8 * 1024 * 1024;
const MAX_IMAGES: usize = 32;

pub(super) fn code(root: &Path) -> io::Result<Option<i64>> {
    unique_in_engine(root, dispatch_literal)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BlurVariant {
    ColouredBox,
    BlackBox,
    Weighted,
}

pub(super) fn blur(root: &Path, version: u32) -> io::Result<Option<BlurVariant>> {
    unique_in_engine(root, |code| {
        if version == 555 {
            text_outline(code)?;
        }
        blur_variant(code)
    })
}

fn blur_variant(code: &[u8]) -> Option<BlurVariant> {
    // These instruction sequences are in the three case-6 workers.
    // The coloured worker loads three SET2 bytes, the black worker
    // uses its shorter stack frame, and the weighted worker initializes
    // a 256-entry table. Relative call addresses are outside the signatures.
    let signatures = [
        (b"\x85\xd2\xbb\x01\0\0\0\x7e\x02\x8b\xda\x8b\xc8\xc1\xf9\x10\x0f\xb6\xc9\x89\x8c\x24\x34\x84\0\0".as_slice(), BlurVariant::ColouredBox),
        (b"\x85\xc0\xbb\x01\0\0\0\x7e\x02\x8b\xd8\x8d\x04\x12\x03\xc0\x89\x84\x24\x14\x84\0\0".as_slice(), BlurVariant::BlackBox),
        (b"\x8d\x3c\x1b\x33\xc0\xc7\x84\x84\x34\x84\0\0\x01\0\0\0\x40\x3d\0\x01\0\0\x7c\xed".as_slice(), BlurVariant::Weighted),
    ];
    let mut hits = signatures.into_iter().filter_map(|(signature, variant)| {
        code.windows(signature.len())
            .any(|bytes| bytes == signature)
            .then_some(variant)
    });
    let answer = hits.next()?;
    hits.next().is_none().then_some(answer)
}

pub(super) fn text_cross(root: &Path) -> io::Result<Option<bool>> {
    unique_in_engine(root, text_outline)
}

fn text_outline(code: &[u8]) -> Option<bool> {
    // Both 555 outlines use the same worker ABI. In the first stamp the
    // nine-point version adds radius to X and subtracts it from Y. The
    // cross version leaves Y unchanged. Older installers also include the
    // nine-point code. The call after its first offset distinguishes the
    // 555 glyph worker at this site from the 481 worker.
    let nine = b"\x8b\xbc\x24\x80\x00\x00\x00\x8b\x44\x24\x7c\x8d\x3c\x38\x89\x7c\x24\x34\x8b\xbc\x24\x84\x00\x00\x00\x2b\xf8\x89\x7c\x24\x38\x0f\xbe\x44\x24\x64\x88\x44\x24\x0c";
    let cross = b"\x0f\xbe\x44\x24\x60\x88\x44\x24\x0c\x0f\xbe\x44\x24\x64\x88\x44\x24\x10\x8b\x7c\x24\x68\x89\x7c\x24\x14\x8b\x7c\x24\x6c\x89\x7c\x24\x18\x8b\x44\x24\x70\x89\x44\x24\x1c\x8b\x44\x24\x7c\x8b\x7c\x24\x78\x8d\x3c\x07\x89\x7c\x24\x20\x8b\xbc\x24\x80\x00\x00\x00\x89\x7c\x24\x24";
    let contains = |signature: &[u8]| code.windows(signature.len()).any(|p| p == signature);
    let has_nine = code
        .windows(0x76)
        .any(|stamp| stamp.starts_with(nine) && &stamp[0x71..] == b"\xe8\x2c\x24\x00\x00");
    match (has_nine, contains(cross)) {
        (true, false) => Some(false),
        (false, true) => Some(true),
        _ => None,
    }
}

fn unique_in_engine<T: Copy + Eq>(
    root: &Path,
    detect: impl Fn(&[u8]) -> Option<T>,
) -> io::Result<Option<T>> {
    let mut result = None;
    let mut images = 0;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_file()
            || !entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            continue;
        }
        images += 1;
        if images > MAX_IMAGES {
            return Ok(None);
        }
        let mut data = Vec::new();
        File::open(entry.path())?
            .take(MAX_IMAGE_SIZE + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 > MAX_IMAGE_SIZE {
            continue;
        }
        if let Some(value) = program_text(&data).and_then(&detect) {
            if result.is_some_and(|old| old != value) {
                return Ok(None);
            }
            result = Some(value);
        }
    }
    Ok(result)
}

fn program_text(image: &[u8]) -> Option<&[u8]> {
    if image.get(..2)? != b"MZ" {
        return None;
    }
    let dos = u32_at(image, 0x3c)? as usize;
    let pe = image.get(dos..)?;
    if pe.get(..6)? != b"PE\0\0\x4c\x01" {
        return None;
    }
    let count = u16::from_le_bytes(pe.get(6..8)?.try_into().ok()?) as usize;
    let header_size = u16::from_le_bytes(pe.get(20..22)?.try_into().ok()?) as usize;
    let sections = pe.get(24 + header_size..)?;
    for section in sections.as_chunks::<40>().0.iter().take(count) {
        if &section[..8] == b".text\0\0\0" {
            let size = u32_at(section, 16)? as usize;
            let start = u32_at(section, 20)? as usize;
            return image.get(start..start.checked_add(size)?);
        }
    }
    None
}

fn dispatch_literal(code: &[u8]) -> Option<i64> {
    // The first branch tests a 64-bit selector for 1. The adjacent
    // comparison with 10 identifies the command's dispatch sequence.
    let compares = |bytes: &[u8], value: i8| {
        bytes.starts_with(&[
            0x8d,
            0x71,
            value.wrapping_neg() as u8,
            0x0b,
            0xf2,
            0x0f,
            0x84,
        ])
    };
    let mut matches = code.windows(22).enumerate().filter_map(|(offset, pair)| {
        if !compares(pair, 1) || !compares(&pair[11..], 10) {
            return None;
        }
        let displacement = u32_at(pair, 7)? as i32;
        let target = (offset + 11).checked_add_signed(displacement as isize)?;
        let body = code.get(target..)?.get(..30)?;
        // mov [esp+8], low; mov [esp+12], high; load the destination;
        // call the numeric writer, then jump back to the dispatch epilogue.
        if body[..4] != [0xc7, 0x44, 0x24, 0x08]
            || body[8..12] != [0xc7, 0x44, 0x24, 0x0c]
            || body[16..21] != [0x8b, 0xc3, 0x8b, 0xd5, 0xe8]
            || body[25] != 0xe9
        {
            return None;
        }
        let writer = (target + 25).checked_add_signed(u32_at(body, 21)? as i32 as isize)?;
        let epilogue = (target + 30).checked_add_signed(u32_at(body, 26)? as i32 as isize)?;
        if writer >= code.len() || epilogue >= code.len() {
            return None;
        }
        let low = i64::from(u32_at(body, 4)?);
        let high = i64::from(u32_at(body, 12)?);
        Some((high << 32) | low)
    });
    let answer = matches.next()?;
    matches.next().is_none().then_some(answer)
}

fn u32_at(bytes: &[u8], start: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(start..start + 4)?.try_into().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::{dispatch_literal, text_outline};

    #[test]
    fn recognizes_both_555_outline_workers_and_rejects_conflicting_code() {
        // Instruction bytes at Sacrifice 0x4292e6 and Neko-nin 0x428c64.
        let nine = b"\x8b\xbc\x24\x80\x00\x00\x00\x8b\x44\x24\x7c\x8d\x3c\x38\x89\x7c\x24\x34\x8b\xbc\x24\x84\x00\x00\x00\x2b\xf8\x89\x7c\x24\x38\x0f\xbe\x44\x24\x64\x88\x44\x24\x0c";
        let cross = b"\x0f\xbe\x44\x24\x60\x88\x44\x24\x0c\x0f\xbe\x44\x24\x64\x88\x44\x24\x10\x8b\x7c\x24\x68\x89\x7c\x24\x14\x8b\x7c\x24\x6c\x89\x7c\x24\x18\x8b\x44\x24\x70\x89\x44\x24\x1c\x8b\x44\x24\x7c\x8b\x7c\x24\x78\x8d\x3c\x07\x89\x7c\x24\x20\x8b\xbc\x24\x80\x00\x00\x00\x89\x7c\x24\x24";
        let mut sacrifice = [0; 0x76];
        sacrifice[..nine.len()].copy_from_slice(nine);
        sacrifice[0x71..].copy_from_slice(b"\xe8\x2c\x24\x00\x00");
        let mut installer = sacrifice;
        installer[0x72] = 0x24;
        assert_eq!(text_outline(&sacrifice), Some(false));
        assert_eq!(text_outline(&installer), None);
        assert_eq!(text_outline(cross), Some(true));
        assert_eq!(text_outline(&[sacrifice.as_slice(), cross].concat()), None);
        assert_eq!(text_outline(b""), None);
    }

    #[test]
    fn reads_the_result_from_the_dispatch_branch() {
        let mut code = [0; 64];
        code[..7].copy_from_slice(&[0x8d, 0x71, 0xff, 0x0b, 0xf2, 0x0f, 0x84]);
        code[7..11].copy_from_slice(&21i32.to_le_bytes());
        code[11..18].copy_from_slice(&[0x8d, 0x71, 0xf6, 0x0b, 0xf2, 0x0f, 0x84]);
        code[32..36].copy_from_slice(&[0xc7, 0x44, 0x24, 0x08]);
        code[36..40].copy_from_slice(&8001u32.to_le_bytes());
        code[40..44].copy_from_slice(&[0xc7, 0x44, 0x24, 0x0c]);
        code[48..53].copy_from_slice(&[0x8b, 0xc3, 0x8b, 0xd5, 0xe8]);
        code[57] = 0xe9;
        assert_eq!(dispatch_literal(&code), Some(8001));
        code[14] = 0;
        assert_eq!(dispatch_literal(&code), None);
    }
}
