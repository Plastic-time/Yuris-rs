use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows_sys::Win32::UI::Shell::{
    CSIDL_APPDATA, CSIDL_PERSONAL, SHGetSpecialFolderPathA, SHGetSpecialFolderPathW,
};

/// Query the same ANSI folders as startup, without creating either directory.
/// Failed calls remain unknown rather than being replaced with environment paths.
pub fn system_folders() -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    (folder(CSIDL_APPDATA), folder(CSIDL_PERSONAL))
}

/// The physical folder for modern save modes. Keep its Unicode filesystem name
/// separate from the raw ANSI bytes exposed to scripts.
pub fn save_folder(mode: u8) -> Option<PathBuf> {
    let id = match mode {
        1 => CSIDL_APPDATA,
        2 | 3 => CSIDL_PERSONAL,
        _ => return None,
    };
    let mut units = [0; 261];
    // fCreate=0 leaves folder creation to the first actual save write.
    if unsafe { SHGetSpecialFolderPathW(std::ptr::null_mut(), units.as_mut_ptr(), id as i32, 0) }
        == 0
    {
        return None;
    }
    let end = units.iter().position(|&unit| unit == 0)?;
    Some(PathBuf::from(OsString::from_wide(&units[..end])))
}

fn folder(id: u32) -> Option<Vec<u8>> {
    let mut bytes = [0u8; 261];
    // This host boundary keeps ANSI bytes intact, including the active code page.
    if unsafe { SHGetSpecialFolderPathA(std::ptr::null_mut(), bytes.as_mut_ptr(), id as i32, 0) }
        == 0
    {
        return None;
    }
    let end = bytes.iter().position(|&byte| byte == 0)?;
    Some(bytes[..end].to_vec())
}
