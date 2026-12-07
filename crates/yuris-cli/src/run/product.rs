//! Recognize known engine routines in PE32 code without loading it.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use yuris_core::vm::{FileCase, SoundPlayRetry};

const MAX_IMAGE_SIZE: u64 = 8 * 1024 * 1024;
const MAX_IMAGES: usize = 32;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Behaviors {
    pub product_code: Option<i64>,
    pub blur: Option<BlurVariant>,
    pub text_cross: Option<bool>,
    pub sound_play_retry: Option<SoundPlayRetry>,
    pub file_case: Option<FileCase>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BlurVariant {
    ColouredBox,
    BlackBox,
    Weighted,
}

#[cfg(test)]
fn blur(root: &Path, version: u32) -> io::Result<Option<BlurVariant>> {
    Ok(read(root, version)?.blur)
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

#[cfg(test)]
fn text_cross(root: &Path) -> io::Result<Option<bool>> {
    Ok(read(root, 555)?.text_cross)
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

/// Each field can become unknown without discarding the other fields.
struct Field<T> {
    value: Option<T>,
    conflict: bool,
}

impl<T: Copy + Eq> Field<T> {
    fn new() -> Self {
        Self {
            value: None,
            conflict: false,
        }
    }

    fn add(&mut self, found: Result<Option<T>, ()>) {
        match found {
            Err(()) => self.conflict = true,
            Ok(Some(value)) => {
                self.conflict |= self.value.is_some_and(|old| old != value);
                self.value = Some(value);
            }
            Ok(None) => {}
        }
    }

    fn get(self) -> Option<T> {
        (!self.conflict).then_some(self.value).flatten()
    }
}

pub(super) fn read(root: &Path, version: u32) -> io::Result<Behaviors> {
    let mut product_code = Field::new();
    let mut blur = Field::new();
    let mut text_cross = Field::new();
    let mut sound_play_retry = Field::new();
    let mut file_case = Field::new();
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
            return Ok(Behaviors::default());
        }
        let mut data = Vec::new();
        // Virus scanners refuse to open some files in game folders. That must
        // not keep the game from starting.
        let read = File::open(entry.path())
            .and_then(|file| file.take(MAX_IMAGE_SIZE + 1).read_to_end(&mut data));
        if read.is_err() || data.len() as u64 > MAX_IMAGE_SIZE {
            continue;
        }
        if let Some(code) = program_text(&data) {
            let outline = text_outline(code);
            product_code.add(Ok(dispatch_literal(code)));
            text_cross.add(Ok(outline));
            // 555 games come with a 481 installer. Only the game has a 555 outline.
            if version != 555 || outline.is_some() {
                blur.add(Ok(blur_variant(code)));
                sound_play_retry.add(play_retry(code));
                file_case.add(file_case_of(code));
            }
        }
    }
    Ok(Behaviors {
        product_code: product_code.get(),
        blur: blur.get(),
        text_cross: text_cross.get(),
        sound_play_retry: sound_play_retry.get(),
        file_case: file_case.get(),
    })
}

/// When FILEACT lowercases FILE, from the instructions that load it. `??`
/// stands for an address or a short jump offset.
fn file_case_of(code: &[u8]) -> Result<Option<FileCase>, ()> {
    const LOAD: &str = "85 c0 75 04 33 db eb ?? 8b 1c 85 ?? ?? ?? ??";
    let signatures = [
        // 481, 500 and 555: clear a flag, test FILE's presence byte, load
        // its value and call the routine that lowers it in place.
        (
            [
                "c6 05 ?? ?? ?? ?? 00 0f b6 05 ?? ?? ?? ??",
                LOAD,
                "8b c3 e8",
            ],
            FileCase::OnRead,
        ),
        // Sacrifice Villains `0x43dd00` only rewrites separators inline.
        (
            [
                "c6 05 ?? ?? ?? ?? 00 0f b6 05 ?? ?? ?? ??",
                LOAD,
                "8b eb 0f be 0b",
            ],
            FileCase::BeforeFileSteps,
        ),
        // 290 clears two flags with AL.
        (
            [
                "33 c0 a2 ?? ?? ?? ?? a2 ?? ?? ?? ?? 0f b6 05 ?? ?? ?? ??",
                LOAD,
                "8b c3 e8",
            ],
            FileCase::OnRead,
        ),
        // 247 lowers FILE, then turns '/' into '\'.
        (
            [
                "8b 3c 85 ?? ?? ?? ?? 8b c7 e8 ?? ?? ?? ??",
                "8b c7 6a 2f 5a 6a 5c 59",
                "e8",
            ],
            FileCase::OnRead,
        ),
    ];
    let mut found = None;
    for (parts, case) in signatures {
        // A malformed pattern never matches.
        let Some(pattern) = parts
            .iter()
            .flat_map(|part| part.split_ascii_whitespace())
            .map(|byte| match byte {
                "??" => Some(None),
                hex => u8::from_str_radix(hex, 16).ok().map(Some),
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        for window in code.windows(pattern.len()) {
            let hit = window
                .iter()
                .zip(&pattern)
                .all(|(byte, expected)| expected.is_none_or(|expected| *byte == expected));
            if hit && found.replace(case).is_some() {
                return Err(());
            }
        }
    }
    Ok(found)
}

fn play_retry(code: &[u8]) -> Result<Option<SoundPlayRetry>, ()> {
    let mut found = None;
    for body in code.windows(33) {
        // push index; call [operation*4+table]; pop ecx. Address operands
        // are deliberately outside the comparisons. Then inspect the signed
        // result branches and the write of ACK=1 to the queued index.
        if body[..4] != [0x52, 0xff, 0x14, 0x8d] || body[8] != 0x59 {
            continue;
        }
        let (offset, value) = if body[9..15] == [0x85, 0xc0, 0x7c, 0x46, 0x7e, 0x41] {
            (15, SoundPlayRetry::Retry)
        } else {
            (9, SoundPlayRetry::Acknowledge)
        };
        if body[offset..offset + 2] != [0x8b, 0x15]
            || body[offset + 6] != 0xa1
            || body[offset + 11..offset + 18] != [0xc7, 0x04, 0x90, 1, 0, 0, 0]
        {
            continue;
        }
        if found.replace(value).is_some() {
            return Err(());
        }
    }
    Ok(found)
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
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{BlurVariant, MAX_IMAGE_SIZE, MAX_IMAGES};
    use super::{blur, blur_variant, dispatch_literal, text_cross, text_outline};

    const CROSS: &[u8] = b"\x0f\xbe\x44\x24\x60\x88\x44\x24\x0c\x0f\xbe\x44\x24\x64\x88\x44\x24\x10\x8b\x7c\x24\x68\x89\x7c\x24\x14\x8b\x7c\x24\x6c\x89\x7c\x24\x18\x8b\x44\x24\x70\x89\x44\x24\x1c\x8b\x44\x24\x7c\x8b\x7c\x24\x78\x8d\x3c\x07\x89\x7c\x24\x20\x8b\xbc\x24\x80\x00\x00\x00\x89\x7c\x24\x24";
    const BLACK_BLUR: &[u8] =
        b"\x85\xc0\xbb\x01\0\0\0\x7e\x02\x8b\xd8\x8d\x04\x12\x03\xc0\x89\x84\x24\x14\x84\0\0";
    const WEIGHTED_BLUR: &[u8] =
        b"\x8d\x3c\x1b\x33\xc0\xc7\x84\x84\x34\x84\0\0\x01\0\0\0\x40\x3d\0\x01\0\0\x7c\xed";

    fn queue(retry: bool) -> Vec<u8> {
        let mut code = b"\x52\xff\x14\x8d\x11\x22\x33\x44\x59".to_vec();
        if retry {
            code.extend(b"\x85\xc0\x7c\x46\x7e\x41");
        }
        code.extend(b"\x8b\x15\x11\x22\x33\x44\xa1\x55\x66\x77\x88\xc7\x04\x90\x01\0\0\0");
        code.resize(40, 0x90);
        code
    }

    #[test]
    fn behavior_fields_are_independent_and_assets_keep_the_first_snapshot() {
        use yuris_core::vm::SoundPlayRetry::{Acknowledge, Retry};
        let code = [CROSS, WEIGHTED_BLUR, &queue(true)].concat();
        let folder = Folder::new("behaviors", &[("game.exe", &image(&code))]);
        let assets = crate::run::assets::Assets::new(folder.path()).unwrap();
        let first = assets.engine_behaviors(555).unwrap();
        assert_eq!(first.sound_play_retry, Some(Retry));
        assert_eq!(first.text_cross, Some(true));
        assert_eq!(first.blur, Some(BlurVariant::Weighted));
        folder.add("other.exe", &image(&[CROSS, &queue(false)].concat()));
        let conflict = super::read(folder.path(), 555).unwrap();
        assert_eq!(conflict.sound_play_retry, None);
        assert_eq!(conflict.text_cross, first.text_cross);
        assert_eq!(conflict.blur, first.blur);
        assert_eq!(assets.engine_behaviors(555).unwrap(), first);
        folder.add(
            "game.exe",
            &image(&[CROSS, &queue(false), &queue(false)].concat()),
        );
        assert_eq!(
            super::read(folder.path(), 555).unwrap().sound_play_retry,
            None
        );
        folder.add("game.exe", &image(&[CROSS, &queue(false)].concat()));
        assert_eq!(
            super::read(folder.path(), 555).unwrap().sound_play_retry,
            Some(Acknowledge)
        );
        assert_eq!(assets.engine_behaviors(555).unwrap(), first);
    }

    #[test]
    fn the_queue_of_a_bundled_481_installer_does_not_count_in_555() {
        use yuris_core::vm::SoundPlayRetry::{Acknowledge, Retry};
        // Sacrifice Villains ships a 481 installer, which retries, next to
        // a game that does not. Its outline belongs to neither 555 build.
        let installer = image(&queue(true));
        for retry in [false, true] {
            let game = image(&[nine(), queue(retry)].concat());
            let folder = Folder::new(
                "installer",
                &[("inst.exe", &installer), ("game.exe", &game)],
            );
            let expected = if retry { Retry } else { Acknowledge };
            assert_eq!(
                super::read(folder.path(), 555).unwrap().sound_play_retry,
                Some(expected)
            );
        }
        let folder = Folder::new("installer", &[("inst.exe", &installer)]);
        assert_eq!(
            super::read(folder.path(), 555).unwrap().sound_play_retry,
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn an_executable_that_cannot_be_opened_is_skipped() {
        use std::os::windows::fs::OpenOptionsExt;
        use yuris_core::vm::SoundPlayRetry::Retry;
        let folder = Folder::new(
            "locked",
            &[
                ("game.exe", &image(&[CROSS, &queue(true)].concat())),
                ("other.exe", b"MZ"),
            ],
        );
        let _locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(folder.path().join("other.exe"))
            .unwrap();
        let found = super::read(folder.path(), 555).unwrap();
        assert_eq!(found.sound_play_retry, Some(Retry));
    }

    #[test]
    fn sound_queue_completion_requires_one_instruction_feature() {
        use yuris_core::vm::SoundPlayRetry::{Acknowledge, Retry};
        assert_eq!(super::play_retry(&queue(false)), Ok(Some(Acknowledge)));
        assert_eq!(super::play_retry(&queue(true)), Ok(Some(Retry)));
        assert_eq!(super::play_retry(b""), Ok(None));
        assert_eq!(
            super::play_retry(&[queue(true), queue(true)].concat()),
            Err(())
        );
        assert_eq!(
            super::play_retry(&[queue(false), queue(true)].concat()),
            Err(())
        );
        // Addresses are relocation operands, not part of the feature.
        let mut relocated = queue(true);
        relocated[4..8].fill(0x99);
        relocated[17..21].fill(0x99);
        relocated[22..26].fill(0x99);
        assert_eq!(super::play_retry(&relocated), Ok(Some(Retry)));
        // Every structural byte is required, including both signed branches.
        for at in [
            0, 1, 2, 3, 8, 9, 10, 11, 12, 13, 14, 15, 16, 21, 26, 27, 28, 29, 30, 31, 32,
        ] {
            let mut damaged = queue(true);
            damaged[at] ^= 0x40;
            assert_eq!(super::play_retry(&damaged), Ok(None), "byte {at}");
        }
    }

    /// Instruction bytes with sample address operands.
    fn hex(text: &str) -> Vec<u8> {
        text.split_ascii_whitespace()
            .map(|byte| u8::from_str_radix(byte, 16).unwrap())
            .collect()
    }

    const EAGER: &str = "c6 05 11 22 55 66 00 0f b6 05 11 22 55 66 85 c0 75 04 33 db eb 77 8b 1c 85 11 22 55 66 8b c3 e8";
    const LAZY: &str = "c6 05 11 22 55 66 00 0f b6 05 11 22 55 66 85 c0 75 04 33 db eb 77 8b 1c 85 11 22 55 66 8b eb 0f be 0b";
    const EAGER_290: &str = "33 c0 a2 11 22 55 66 a2 11 22 55 66 0f b6 05 11 22 55 66 85 c0 75 04 33 db eb 77 8b 1c 85 11 22 55 66 8b c3 e8";
    const EAGER_247: &str = "8b 3c 85 11 22 55 66 8b c7 e8 11 22 55 66 8b c7 6a 2f 5a 6a 5c 59 e8";

    #[test]
    fn fileact_case_comes_from_the_load_of_file() {
        use yuris_core::vm::FileCase::{BeforeFileSteps, OnRead};
        for (code, case) in [
            (EAGER, OnRead),
            (LAZY, BeforeFileSteps),
            (EAGER_290, OnRead),
            (EAGER_247, OnRead),
        ] {
            let code = hex(code);
            assert_eq!(super::file_case_of(&code), Ok(Some(case)), "{code:02x?}");
            // Addresses and the short jump are relocation operands.
            let mut relocated = code.clone();
            for byte in &mut relocated {
                if matches!(*byte, 0x11 | 0x22 | 0x55 | 0x66 | 0x77) {
                    *byte = 0x99;
                }
            }
            assert_eq!(super::file_case_of(&relocated), Ok(Some(case)));
            for at in 0..code.len() {
                if matches!(code[at], 0x11 | 0x22 | 0x55 | 0x66 | 0x77) {
                    continue;
                }
                let mut damaged = code.clone();
                damaged[at] ^= 0x40;
                assert_eq!(
                    super::file_case_of(&damaged),
                    Ok(None),
                    "{code:02x?} byte {at}"
                );
            }
        }
        assert_eq!(super::file_case_of(b""), Ok(None));
        let both = [hex(EAGER), hex(LAZY)].concat();
        assert_eq!(super::file_case_of(&both), Err(()));
        let twice = [hex(EAGER_247), hex(EAGER_247)].concat();
        assert_eq!(super::file_case_of(&twice), Err(()));
    }

    #[test]
    fn the_fileact_case_of_a_bundled_481_installer_does_not_count_in_555() {
        use yuris_core::vm::FileCase::{BeforeFileSteps, OnRead};
        // Sacrifice Villains lowers FILE late; its 481 installer does not.
        let installer = image(&hex(EAGER));
        let game = image(&[nine(), hex(LAZY)].concat());
        let folder = Folder::new("fileact", &[("inst.exe", &installer), ("game.exe", &game)]);
        assert_eq!(
            super::read(folder.path(), 555).unwrap().file_case,
            Some(BeforeFileSteps)
        );
        // In 481 both count, and the disagreement leaves the case unknown.
        assert_eq!(super::read(folder.path(), 481).unwrap().file_case, None);
        // euphoria ships a 290 installer; both lower FILE when reading it.
        let folder = Folder::new(
            "fileact-500",
            &[
                ("inst.exe", &image(&hex(EAGER_290))),
                ("game.exe", &image(&hex(EAGER))),
            ],
        );
        assert_eq!(
            super::read(folder.path(), 500).unwrap().file_case,
            Some(OnRead)
        );
    }

    fn nine() -> Vec<u8> {
        let start = b"\x8b\xbc\x24\x80\x00\x00\x00\x8b\x44\x24\x7c\x8d\x3c\x38\x89\x7c\x24\x34\x8b\xbc\x24\x84\x00\x00\x00\x2b\xf8\x89\x7c\x24\x38\x0f\xbe\x44\x24\x64\x88\x44\x24\x0c";
        let mut code = start.to_vec();
        code.resize(0x71, 0);
        code.extend(b"\xe8\x2c\x24\x00\x00");
        code
    }

    /// A PE32 file with nothing but a `.text` section.
    fn image(code: &[u8]) -> Vec<u8> {
        let mut data = vec![0; 0x80];
        data[..2].copy_from_slice(b"MZ");
        data[0x3c] = 0x40;
        data[0x40..0x48].copy_from_slice(b"PE\0\0\x4c\x01\x01\0");
        data[0x58..0x60].copy_from_slice(b".text\0\0\0");
        data[0x68..0x6c].copy_from_slice(&(code.len() as u32).to_le_bytes());
        data[0x6c] = 0x80;
        data.extend(code);
        data
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
            let name = format!("yuris-{name}-{}", std::process::id());
            let folder = Self(std::env::temp_dir().join(name));
            fs::create_dir_all(&folder.0).unwrap();
            for (name, data) in files {
                folder.add(name, data);
            }
            folder
        }

        fn add(&self, name: &str, data: &[u8]) {
            fs::write(self.0.join(name), data).unwrap();
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_programs_in_the_game_folder_that_agree_identify_the_engine() {
        let nine = image(&nine());
        let cross = image(CROSS);
        let folder = Folder::new("engine", &[("game.dat", &nine), ("setup.exe", b"MZ")]);
        fs::create_dir(folder.path().join("tools.exe")).unwrap();
        fs::write(folder.path().join("tools.exe").join("game.exe"), &nine).unwrap();
        assert_eq!(text_cross(folder.path()).unwrap(), None);
        folder.add("game.EXE", &cross);
        assert_eq!(text_cross(folder.path()).unwrap(), Some(true));
        folder.add("copy.exe", &cross);
        assert_eq!(text_cross(folder.path()).unwrap(), Some(true));
        folder.add("other.exe", &nine);
        assert_eq!(text_cross(folder.path()).unwrap(), None);
    }

    #[test]
    fn a_large_program_or_a_folder_full_of_programs_is_not_searched() {
        let mut data = image(CROSS);
        data.resize(MAX_IMAGE_SIZE as usize, 0);
        let folder = Folder::new("size", &[("game.exe", &data)]);
        assert_eq!(text_cross(folder.path()).unwrap(), Some(true));
        data.push(0);
        folder.add("game.exe", &data);
        assert_eq!(text_cross(folder.path()).unwrap(), None);

        let folder = Folder::new("many", &[("game.exe", &image(CROSS))]);
        for index in 1..MAX_IMAGES {
            folder.add(&format!("{index}.exe"), b"");
        }
        assert_eq!(text_cross(folder.path()).unwrap(), Some(true));
        folder.add("more.exe", b"");
        assert_eq!(text_cross(folder.path()).unwrap(), None);
    }

    #[test]
    fn a_555_blur_worker_counts_only_next_to_a_555_outline() {
        let game = image(&[CROSS, WEIGHTED_BLUR].concat());
        // Neko-nin ships an older installer with the 481 worker.
        let installer = image(BLACK_BLUR);
        let folder = Folder::new("blur", &[("game.exe", &game), ("inst.exe", &installer)]);
        let found = |version| blur(folder.path(), version).unwrap();
        assert_eq!(found(555), Some(BlurVariant::Weighted));
        assert_eq!(found(481), None);
        fs::remove_file(folder.path().join("game.exe")).unwrap();
        assert_eq!(found(555), None);
        assert_eq!(found(481), Some(BlurVariant::BlackBox));

        assert_eq!(blur_variant(b""), None);
        assert_eq!(blur_variant(&[BLACK_BLUR, WEIGHTED_BLUR].concat()), None);
    }

    #[test]
    fn recognizes_both_555_outline_workers_and_rejects_conflicting_code() {
        // Instruction bytes at Sacrifice 0x4292e6 and Neko-nin 0x428c64.
        let sacrifice = nine();
        let mut installer = sacrifice.clone();
        installer[0x72] = 0x24;
        assert_eq!(text_outline(&sacrifice), Some(false));
        assert_eq!(text_outline(&installer), None);
        assert_eq!(text_outline(CROSS), Some(true));
        assert_eq!(text_outline(&[sacrifice.as_slice(), CROSS].concat()), None);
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
