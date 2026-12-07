//! Hands a web page or a folder to the desktop shell.

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::Window;

/// A target the host has already checked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShellTarget<'a> {
    Url(&'a str),
    Folder(&'a Path),
}

/// Opens the target with the shell's `open` verb in a normal window, without
/// parameters or a working folder. The owner window, if any, owns the
/// messages the shell shows.
pub fn shell_open(owner: Option<&Window>, target: ShellTarget<'_>) -> io::Result<()> {
    let file = match target {
        ShellTarget::Url(url) => OsStr::new(url),
        ShellTarget::Folder(folder) => folder.as_os_str(),
    };
    let file = wide(file.encode_wide())?;
    let verb = wide("open".encode_utf16())?;
    let owner = owner.map_or(null_mut(), Window::handle);
    // The shell may hand the target on through COM.
    let _apartment = Apartment::enter()?;
    // SAFETY: Both strings end with their only NUL and outlive the call. The
    // owner is null or a live window of this thread. The other pointers are
    // null, which the API accepts.
    let result = unsafe {
        ShellExecuteW(
            owner,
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

fn wide(units: impl Iterator<Item = u16>) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = units.collect();
    if wide.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    wide.push(0);
    Ok(wide)
}

/// The single-threaded apartment that Microsoft asks of ShellExecute callers,
/// for one call on this thread. A thread already in the multithreaded
/// apartment stays there.
struct Apartment {
    entered: bool,
}

impl Apartment {
    fn enter() -> io::Result<Self> {
        // SAFETY: The reserved pointer must be null. The value stays on this
        // thread, where Drop balances a successful call.
        let result = unsafe {
            CoInitializeEx(
                null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        match result {
            // S_OK, or S_FALSE when this thread already had the apartment.
            0.. => Ok(Self { entered: true }),
            RPC_E_CHANGED_MODE => Ok(Self { entered: false }),
            error => Err(io::Error::other(format!(
                "CoInitializeEx returned {error:#010x}"
            ))),
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.entered {
            // SAFETY: This balances the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ptr::null;

    use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

    use super::Apartment;

    #[test]
    fn the_shell_apartment_is_left_as_it_was_found() {
        std::thread::spawn(|| {
            // SAFETY: The reserved pointer is null; the calls below balance it.
            let multithreaded = || unsafe { CoInitializeEx(null(), COINIT_MULTITHREADED as u32) };
            drop(Apartment::enter().unwrap());
            // S_OK: leaving the apartment returned the thread to no model.
            assert_eq!(multithreaded(), 0);
            let apartment = Apartment::enter().unwrap();
            assert!(!apartment.entered);
            drop(apartment);
            // S_FALSE: the multithreaded apartment is still there.
            assert_eq!(multithreaded(), 1);
            // SAFETY: These balance the two successful calls above.
            unsafe {
                CoUninitialize();
                CoUninitialize();
            }
        })
        .join()
        .unwrap();
    }
}
