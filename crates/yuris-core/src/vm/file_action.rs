//! FILEACT in versions 247, 290, 481, 500 and 555.
//!
//! The handlers (247 `0x4210f4`; 290 `0x42a8d8`; 481 `0x440c74` and
//! `0x4409c4`; 500 `0x432914` and `0x432818`; 555 `0x43d808`, `0x43da8c`
//! and `0x43dd00`) share one file chain: CREATE, then COPY, then DELETE,
//! each selected by presence alone. EXEC and EXEC2 follow it; a bitmap
//! export (ID) precedes it. CGCASH and SOUNDCASH only fill a cache of
//! resources that are read the same way without it.
//!
//! 247 has no CREATE, and its DELETE removes only FOLDER, which gets no
//! trailing separator. 500 appends `.sd` to FILE before DeleteFileA unless
//! the name already ends with it.

use super::native::{Operands, boundaries, lead};
use super::{Fault, Host, Program, State};

/// One native FILEACT file operation. Paths stop at the first NUL and carry
/// the engine's in-place normalization: single-byte `A`..`Z` lowered and
/// `/` turned into `\`, with CP932 pairs left alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileAction<'a> {
    /// CreateDirectoryA on each prefix that ends before a single-byte `\`.
    /// The folder always ends with one.
    CreateFolder(&'a [u8]),
    /// CopyFileA with bFailIfExists FALSE: the destination is replaced.
    Copy { from: &'a [u8], to: &'a [u8] },
    /// DeleteFileA.
    DeleteFile(&'a [u8]),
    /// RemoveDirectoryA, which removes only an empty folder.
    RemoveFolder(&'a [u8]),
}

/// True when the command is complete. False leaves it, or the part after
/// the first operation the host declined, to the host's stub path.
pub(super) fn execute<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<bool, Fault> {
    let version = input.script.header.version;
    if !matches!(version, 247 | 290 | 481 | 500 | 555) {
        return Ok(false);
    }
    // The export runs first, and a missing source node ends the command
    // before any file operation. 290 also exports for NO alone.
    if input.argument(b"ID").is_some() || version == 290 && input.argument(b"NO").is_some() {
        return Ok(false);
    }
    let present = |name: &[u8]| input.argument(name).is_some();
    let file = path(program, state, input, b"FILE")?;
    let file2 = path(program, state, input, b"FILE2")?;
    let folder = path(program, state, input, b"FOLDER")?;
    let folder = if version == 247 {
        folder
    } else {
        folder.map(with_separator).transpose()?
    };
    // 500 `0x432de1` extends the name in place, case-insensitively.
    let deleted = match &file {
        Some(file) if version == 500 && !ends_with_sd(file) => {
            let mut name = Vec::new();
            name.try_reserve_exact(file.len() + 3)
                .map_err(Fault::Allocation)?;
            name.extend_from_slice(file);
            name.extend_from_slice(b".sd");
            Some(name)
        }
        _ => None,
    };
    let mut actions = Vec::new();
    if present(b"CREATE") && version != 247 {
        // The helper reads the first byte of FOLDER before checking it.
        let folder = folder
            .as_deref()
            .ok_or(Fault::Invalid("FILEACT CREATE without FOLDER"))?;
        actions.push(FileAction::CreateFolder(folder));
    }
    if present(b"COPY") {
        match (&file, &file2) {
            (Some(from), Some(to)) => actions.push(FileAction::Copy { from, to }),
            // A null CopyFileA name has not been run against the original.
            _ => return Ok(false),
        }
    }
    if present(b"DELETE") {
        if let Some(file) = deleted.as_ref().or(file.as_ref())
            && version != 247
        {
            actions.push(FileAction::DeleteFile(file));
        }
        if let Some(folder) = &folder {
            actions.push(FileAction::RemoveFolder(folder));
        }
    }
    for action in actions {
        // A later step can depend on an earlier one, as DELETE on a COPY.
        if !host.file_action(action).map_err(Fault::Host)? {
            return Ok(false);
        }
    }
    // EXEC and EXEC2 pass FILE and PARAM to ShellExecuteExA; EXEC2 waits for
    // the process. The VM never starts one.
    Ok(!present(b"EXEC") && !present(b"EXEC2"))
}

fn path<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
    name: &[u8],
) -> Result<Option<Vec<u8>>, Fault> {
    if input.argument(name).is_none() {
        return Ok(None);
    }
    let value = input.value(program, state, name)?.string()?;
    let bytes = value.get();
    let bytes = &bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len())];
    let mut path = Vec::new();
    path.try_reserve_exact(bytes.len() + 1)
        .map_err(Fault::Allocation)?;
    path.extend_from_slice(bytes);
    let mut index = 0;
    while let Some(byte) = path.get_mut(index) {
        if lead(*byte) {
            index += 2;
            continue;
        }
        if *byte == b'/' {
            *byte = b'\\';
        } else {
            byte.make_ascii_lowercase();
        }
        index += 1;
    }
    Ok(Some(path))
}

fn ends_with_sd(name: &[u8]) -> bool {
    name.len() >= 3 && name[name.len() - 3..].eq_ignore_ascii_case(b".sd")
}

/// The engine appends `\` unless a character after the first one is a
/// single-byte `\` at the end. A CP932 trail byte 0x5c does not count.
fn with_separator(mut folder: Vec<u8>) -> Result<Vec<u8>, Fault> {
    let length = folder.len();
    if !boundaries(&folder)
        .skip(1)
        .any(|start| start + 1 == length && folder[start] == b'\\')
    {
        folder.try_reserve(1).map_err(Fault::Allocation)?;
        folder.push(b'\\');
    }
    Ok(folder)
}
