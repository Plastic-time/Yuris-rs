use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows_sys::Win32::Globalization::{
    CP_ACP, CSTR_EQUAL, CompareStringOrdinal, MB_ERR_INVALID_CHARS, MultiByteToWideChar,
};
use windows_sys::Win32::UI::Shell::{
    CSIDL_APPDATA, CSIDL_PERSONAL, SHGetSpecialFolderPathA, SHGetSpecialFolderPathW,
};

/// Query the same ANSI folders as startup, without creating either directory.
/// Failed calls remain unknown rather than being replaced with environment paths.
pub fn system_folders() -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    (folder(CSIDL_APPDATA), folder(CSIDL_PERSONAL))
}

/// Compare system-folder bytes in their actual Windows code page. Decode before
/// normalizing separators so a multibyte trail byte is never treated as ASCII.
pub fn ansi_path_equal(left: &[u8], right: &[u8]) -> bool {
    if left == right {
        return true;
    }
    let (Some(left), Some(right)) = (wide_path(left), wide_path(right)) else {
        return false;
    };
    unsafe {
        CompareStringOrdinal(
            left.as_ptr(),
            left.len() as i32,
            right.as_ptr(),
            right.len() as i32,
            1,
        ) == CSTR_EQUAL
    }
}

fn wide_path(bytes: &[u8]) -> Option<Vec<u16>> {
    let count = i32::try_from(bytes.len()).ok()?;
    let mut units = vec![0; bytes.len()];
    let length = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            MB_ERR_INVALID_CHARS,
            bytes.as_ptr(),
            count,
            units.as_mut_ptr(),
            count,
        )
    };
    if length == 0 {
        return None;
    }
    units.truncate(length as usize);
    for unit in &mut units {
        if *unit == u16::from(b'/') {
            *unit = u16::from(b'\\');
        }
    }
    Some(units)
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

#[cfg(any(test, feature = "testing"))]
pub fn testing_ansi_bytes(text: &str) -> Option<Vec<u8>> {
    use windows_sys::Win32::Globalization::WideCharToMultiByte;
    let wide = text.encode_utf16().collect::<Vec<_>>();
    let mut raw = vec![0; wide.len() * 4];
    let count = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            0,
            wide.as_ptr(),
            wide.len() as i32,
            raw.as_mut_ptr(),
            raw.len() as i32,
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if count == 0 {
        return None;
    }
    raw.truncate(count as usize);
    Some(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_path_aliases_use_the_active_code_page() {
        let raw = testing_ansi_bytes("C:\\native-与ソØ\\Documents").unwrap();
        let mut alias = raw.clone();
        alias[0] = b'c';
        assert!(ansi_path_equal(&raw, &alias));
        alias[2] = b'/';
        let last_separator = alias.len() - b"\\Documents".len();
        alias[last_separator] = b'/';
        assert!(ansi_path_equal(&raw, &alias));
        alias[0] = b'D';
        assert!(!ansi_path_equal(&raw, &alias));
    }
}
