use windows_sys::Win32::UI::Shell::{CSIDL_APPDATA, CSIDL_PERSONAL, SHGetSpecialFolderPathA};

/// Query the same ANSI folders as startup, without creating either directory.
/// Failed calls remain unknown rather than being replaced with environment paths.
pub fn system_folders() -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    (folder(CSIDL_APPDATA), folder(CSIDL_PERSONAL))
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
