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
//!
//! EXEC hands FILE and PARAM to the shell. The VM passes on only web pages
//! and local paths; the host decides whether a path is a folder it may open.
//! A page given to Internet Explorer as its parameter opens as that page.
//! Every other program, and EXEC2, which waits for the process, stays with
//! the stub.

use super::native::{Operands, boundaries, lead};
use super::{Fault, Host, LayerOperation, Program, State};

/// FILEACT's bitmap writers. Compression is selected by its SET operand.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageFormat {
    Bmp,
    Png,
    Jpeg,
    WebP,
}

/// One native FILEACT file operation. Paths stop at the first NUL and carry
/// the engine's in-place normalization: single-byte `A`..`Z` lowered and
/// `/` turned into `\`, with CP932 pairs left alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileAction<'a> {
    /// Write the selected bitmap before CREATE, COPY, DELETE or EXEC.
    /// FILE includes the extension the engine appends in place. SET is
    /// clamped to the selected writer's range; WebP 101 means lossless.
    ExportImage {
        id: &'a [u8],
        file: &'a [u8],
        format: ImageFormat,
        setting: u8,
    },
    /// CreateDirectoryA on each prefix that ends before a single-byte `\`.
    /// The folder always ends with one.
    CreateFolder(&'a [u8]),
    /// CopyFileA with bFailIfExists FALSE: the destination is replaced.
    Copy { from: &'a [u8], to: &'a [u8] },
    /// DeleteFileA.
    DeleteFile(&'a [u8]),
    /// RemoveDirectoryA, which removes only an empty folder.
    RemoveFolder(&'a [u8]),
    /// EXEC of an `http:` or `https:` page, spelled as the engine passes
    /// it: printable ASCII without spaces or quotes. A page in FILE has its
    /// `/` turned into `\` already. A page in the PARAM given to Internet
    /// Explorer keeps the script's spelling.
    OpenUrl(&'a [u8]),
    /// EXEC of a local path in FILE, which the shell gets without
    /// parameters: no URL scheme, network or device prefix, or control
    /// character. The engine leaves it to ShellExecuteExA, so it may name
    /// any file or program; only a host check can tell a folder.
    OpenFolder(&'a [u8]),
}

/// When a FILEACT handler lowercases FILE. Builds of one version differ, so
/// the host reads it from the engine it runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileCase {
    /// As soon as FILE is read: 247 `0x421130`, 290, 481, 500 and Neko-nin
    /// and Drapri among 555.
    OnRead,
    /// Only before CGCASH with a nonzero value, SOUNDCASH, the export, COPY
    /// and DELETE (Sacrifice Villains `0x43dd00`). EXEC alone keeps the case.
    BeforeFileSteps,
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
    let present = |name: &[u8]| input.argument(name).is_some();
    // EXEC may need FILE as written; the file steps always see it lowered.
    let spelled = path(program, state, input, b"FILE", true)?;
    let mut file = spelled.clone().map(lowered);
    let file2 = path(program, state, input, b"FILE2", true)?.map(lowered);
    let folder = path(program, state, input, b"FOLDER", true)?.map(lowered);
    let folder = if version == 247 {
        folder
    } else {
        folder.map(with_separator).transpose()?
    };
    let exporting = present(b"ID") || version == 290 && present(b"NO");
    if exporting {
        let mut id = path(program, state, input, b"ID", false)?.unwrap_or_default();
        let number = if version == 290 {
            b"NO".as_slice()
        } else {
            b"IDNO"
        };
        if present(number) {
            let value = input.value(program, state, number)?.fistp_int()?;
            let flags =
                input.command.arguments[usize::from(input.argument(number).unwrap().id)].flags;
            if flags == 1 && value < 0 || flags == 2 && value < 1 {
                return Err(Fault::Invalid("export image number range"));
            }
            let suffix = format!(".{value}");
            id.try_reserve(suffix.len()).map_err(Fault::Allocation)?;
            id.extend_from_slice(suffix.as_bytes());
        }
        match host
            .layer(&id, 0, LayerOperation::Query(b"EXIST"))
            .map_err(Fault::Host)?
        {
            Some(0) => return Ok(true),
            None => return Ok(false),
            Some(_) => {}
        }
        // A null FILE crashes the native writer. Nothing names an output,
        // so this host-safe path ends the command without writing one.
        let Some(file) = &mut file else {
            return Ok(true);
        };
        let mut format = ImageFormat::Png;
        for (name, selected) in [
            (b"BMP".as_slice(), ImageFormat::Bmp),
            (b"PNG", ImageFormat::Png),
            (b"JPG", ImageFormat::Jpeg),
            (b"WEBP", ImageFormat::WebP),
        ] {
            if input.int(program, state, name, 0)? == 1 {
                format = selected;
            }
        }
        let (extension, default, minimum, maximum) = match format {
            ImageFormat::Bmp => (b".bmp".as_slice(), 0, 0, 0),
            ImageFormat::Png => (b".png".as_slice(), 5, 0, 9),
            ImageFormat::Jpeg => (b".jpg".as_slice(), 90, 1, 100),
            ImageFormat::WebP => (b".webp".as_slice(), 90, 0, 101),
        };
        let setting = input
            .int(program, state, b"SET", default)?
            .clamp(minimum, maximum) as u8;
        if !file.ends_with(extension) {
            file.try_reserve(extension.len())
                .map_err(Fault::Allocation)?;
            file.extend_from_slice(extension);
        }
        if !host
            .file_action(FileAction::ExportImage {
                id: &id,
                file,
                format,
                setting,
            })
            .map_err(Fault::Host)?
        {
            return Ok(false);
        }
    }
    // 500 `0x432de1` extends the name in place, case-insensitively, inside
    // the DELETE branch. EXEC after it sees the longer name.
    let deleted = match &file {
        Some(file) if version == 500 && present(b"DELETE") && !ends_with_sd(file) => {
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
    // The engine's helper reads the first byte of a missing FOLDER and
    // crashes. Nothing names a folder then, so CREATE is skipped.
    if present(b"CREATE")
        && version != 247
        && let Some(folder) = &folder
    {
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
    let file = deleted.as_ref().or(file.as_ref());
    if present(b"EXEC") {
        // The engine crashes without FILE: 290 and later read `*FILE`, and
        // 247 passes the null name to `_splitpath`. It is handled as an
        // empty FILE. Nothing starts, and 247 records the stub of its
        // failed open.
        let (Some(file), Some(spelled)) = (file, spelled.as_deref()) else {
            return Ok(version != 247);
        };
        let lowered = exporting
            || present(b"COPY")
            || present(b"DELETE")
            || present(b"SOUNDCASH")
            || input.int(program, state, b"CGCASH", 0)? != 0;
        // The build decides which spelling the shell receives.
        let exact = match (host.file_action_case(), lowered) {
            (Some(FileCase::OnRead), _) | (_, true) => Some(file.as_slice()),
            (Some(FileCase::BeforeFileSteps), false) => Some(spelled),
            (None, false) => (file.as_slice() == spelled).then_some(spelled),
        };
        let param = path(program, state, input, b"PARAM", false)?;
        return exec(version, file, exact, param.as_deref(), host);
    }
    if present(b"EXEC2") {
        // Like EXEC, then WaitForSingleObject(INFINITE) on the main thread.
        // No sample script uses it, so it is never started here. Without
        // FILE, as with an empty one, there is nothing to start.
        return Ok(file.is_none_or(|file| file.is_empty()));
    }
    Ok(true)
}

/// EXEC of FILE, lowered, and of `exact`, the spelling the engine gives the
/// shell when the build is known. 290 and later skip an empty FILE, then
/// call ShellExecuteExA(NULL verb, FILE, PARAM, SW_SHOWNORMAL) and ignore
/// the result. 247 `0x4211ec` starts an `.exe` with CreateProcessA on FILE,
/// a space and PARAM; it gives anything else to ShellExecuteA("open", FILE,
/// no parameters, SW_SHOWNORMAL) and reports a failure as diagnostic 108000.
fn exec(
    version: u32,
    file: &[u8],
    exact: Option<&[u8]>,
    param: Option<&[u8]>,
    host: &mut impl Host,
) -> Result<bool, Fault> {
    let open = |host: &mut _, action| Host::file_action(host, action).map_err(Fault::Host);
    if file.is_empty() {
        return Ok(version != 247);
    }
    let param = param.filter(|param| !param.is_empty());
    // FILE is lowered and has only single-byte `\` separators by now. `.`
    // is never a CP932 lead or trail byte, so a FILE that ends with `.exe`
    // ends with those four single-byte characters, and `_splitpath` finds
    // that extension exactly then.
    let started = version != 247 || file.ends_with(b".exe");
    if let Some(param) = param
        && started
    {
        // Internet Explorer opens its parameter; PARAM keeps its spelling.
        let browser = [b"iexplore".as_slice(), b"iexplore.exe"].contains(&file_name(file));
        return if browser && web_page(param) {
            open(host, FileAction::OpenUrl(param))
        } else {
            Ok(false)
        };
    }
    // 247 never runs an `.exe` through the shell.
    if version == 247 && started {
        return Ok(false);
    }
    if web_page(file) {
        // A page's path may depend on case.
        return exact.map_or(Ok(false), |page| open(host, FileAction::OpenUrl(page)));
    }
    if local_path(file) {
        // Windows paths ignore case, so either spelling names the folder.
        return open(host, FileAction::OpenFolder(exact.unwrap_or(file)));
    }
    Ok(false)
}

/// `_splitpath`'s file name of FILE: after the last `\` or drive colon.
fn file_name(path: &[u8]) -> &[u8] {
    boundaries(path)
        .filter(|&at| matches!(path[at], b'\\' | b':'))
        .last()
        .map_or(path, |at| &path[at + 1..])
}

/// Whether FILE or PARAM is an `http:` or `https:` page. PARAM keeps the
/// script's case and its `/`.
fn web_page(target: &[u8]) -> bool {
    let separator = |byte: &u8| matches!(byte, b'\\' | b'/');
    let rest = [b"https:".as_slice(), b"http:"]
        .into_iter()
        .find_map(|scheme| {
            target
                .get(..scheme.len())
                .filter(|head| head.eq_ignore_ascii_case(scheme))
                .map(|_| &target[scheme.len()..])
        });
    matches!(rest, Some([first, second, host, ..])
        if separator(first) && separator(second) && !separator(host))
        && target
            .iter()
            .all(|&byte| byte.is_ascii_graphic() && byte != b'"')
}

/// Whether FILE, whose `/` the engine has turned into `\`, is a local path.
fn local_path(target: &[u8]) -> bool {
    let separator = |byte: u8| byte == b'\\';
    // `\\server`, `\\?\` and `\\.\` reach the network or a device.
    if let [first, second, ..] = target
        && separator(*first)
        && separator(*second)
    {
        return false;
    }
    let drive = matches!(target, [letter, b':', next, ..]
        if letter.is_ascii_alphabetic() && separator(*next));
    // A colon is never a CP932 trail byte.
    target
        .iter()
        .enumerate()
        .all(|(at, &byte)| byte >= 0x20 && (byte != b':' || drive && at == 1))
}

/// The operand up to its first NUL. FILE, FILE2 and FOLDER also get `/`
/// turned into `\`, with CP932 pairs left alone.
fn path<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
    name: &[u8],
    separators: bool,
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
    if separators {
        single_bytes(&mut path, |byte| {
            if *byte == b'/' {
                *byte = b'\\';
            }
        });
    }
    Ok(Some(path))
}

/// Single-byte `A`..`Z` lowered, as the engine does in place.
fn lowered(mut path: Vec<u8>) -> Vec<u8> {
    single_bytes(&mut path, u8::make_ascii_lowercase);
    path
}

fn single_bytes(path: &mut [u8], mut each: impl FnMut(&mut u8)) {
    let mut index = 0;
    while let Some(byte) = path.get_mut(index) {
        if lead(*byte) {
            index += 2;
            continue;
        }
        each(byte);
        index += 1;
    }
}

/// The engine compares without case. FILE is lowered already, and `.` is
/// never a CP932 lead or trail byte, so the `sd` after it are single-byte
/// characters.
fn ends_with_sd(name: &[u8]) -> bool {
    name.ends_with(b".sd")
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
