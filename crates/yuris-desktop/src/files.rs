use std::fs::OpenOptions;
use std::io;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::Path;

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

/// Whether two paths open one file, by its volume and index. A missing file is
/// not the same as any other.
pub fn same_file(left: &Path, right: &Path) -> io::Result<bool> {
    let left = identity(left)?;
    Ok(left.is_some() && left == identity(right)?)
}

/// The name of the file system that holds a file or folder, such as `NTFS`.
#[cfg(any(test, feature = "testing"))]
pub fn file_system(path: &Path) -> io::Result<String> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, GetVolumeInformationByHandleW,
    };
    // A folder opens only with backup semantics.
    let file = OpenOptions::new()
        .read(true)
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let mut name = [0u16; 261];
    // SAFETY: The live file owns the handle. Every other output is optional
    // and null, and the length passed is the buffer's own.
    let read = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if read == 0 {
        return Err(io::Error::last_os_error());
    }
    let end = name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(name.len());
    Ok(String::from_utf16_lossy(&name[..end]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_file_system_of_a_folder_and_rejects_a_missing_one() {
        let folder = std::env::temp_dir();
        assert!(!file_system(&folder).unwrap().is_empty());
        let missing = folder.join("yuris-file-system-missing");
        assert!(!missing.exists());
        assert!(file_system(&missing).is_err());
    }
}
