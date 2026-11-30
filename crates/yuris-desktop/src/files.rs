use std::fs::OpenOptions;
use std::io;
use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
use std::path::Path;

use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_READ_ATTRIBUTES, GetFileInformationByHandle,
};

fn identity(path: &Path) -> io::Result<Option<(u32, u32, u32)>> {
    let file = match OpenOptions::new()
        .read(true)
        .access_mode(FILE_READ_ATTRIBUTES)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    // SAFETY: The structure contains integer fields only. The live file owns
    // the handle and the writable structure covers the API's entire output.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    )))
}

/// Compare resolved output paths before either is created or truncated.
/// Existing files use volume/file identity, including hard links. Missing
/// targets use Windows ordinal case comparison on their resolved paths.
pub fn same_output_file(left: &Path, right: &Path) -> io::Result<bool> {
    if let (Some(left), Some(right)) = (identity(left)?, identity(right)?) {
        return Ok(left == right);
    }
    let left = left.as_os_str().encode_wide().collect::<Vec<_>>();
    let right = right.as_os_str().encode_wide().collect::<Vec<_>>();
    let length = |n| i32::try_from(n).map_err(|_| io::Error::other("output path is too long"));
    // SAFETY: Both slices stay alive, and their explicit lengths fit i32.
    let result = unsafe {
        CompareStringOrdinal(
            left.as_ptr(),
            length(left.len())?,
            right.as_ptr(),
            length(right.len())?,
            1,
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(result == CSTR_EQUAL)
}
