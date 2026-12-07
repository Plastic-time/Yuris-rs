//! Hands a web page or a folder to the desktop shell.

use std::io;
use std::path::Path;

/// A target the host has already checked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShellTarget<'a> {
    Url(&'a str),
    Folder(&'a Path),
}

/// Opens the target with the shell's `open` verb in a normal window, without
/// parameters or a working folder.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn shell_open(target: ShellTarget<'_>) -> io::Result<()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let file = match target {
        ShellTarget::Url(url) => OsStr::new(url),
        ShellTarget::Folder(folder) => folder.as_os_str(),
    };
    let file = wide(file.encode_wide())?;
    let verb = wide("open".encode_utf16())?;
    // SAFETY: Both strings end with their only NUL and outlive the call. The
    // other pointers are null, which the API accepts.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success; smaller ones are error codes.
    match result as isize {
        code @ ..=32 => Err(io::Error::other(format!("ShellExecuteW returned {code}"))),
        _ => Ok(()),
    }
}

#[cfg(windows)]
fn wide(units: impl Iterator<Item = u16>) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = units.collect();
    if wide.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    wide.push(0);
    Ok(wide)
}

/// Opens the target with `xdg-open`, or `open` on macOS, without a shell.
#[cfg(not(windows))]
pub fn shell_open(target: ShellTarget<'_>) -> io::Result<()> {
    use std::ffi::OsStr;
    use std::process::{Command, Stdio};

    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = Command::new(program)
        .arg(match target {
            ShellTarget::Url(url) => OsStr::new(url),
            ShellTarget::Folder(folder) => folder.as_os_str(),
        })
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Reap the launcher without blocking the script.
    std::thread::spawn(move || child.wait());
    Ok(())
}
