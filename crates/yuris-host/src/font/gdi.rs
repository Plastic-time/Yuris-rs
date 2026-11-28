use std::{io, ptr};

use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontIndirectW, DEFAULT_CHARSET, DeleteDC, DeleteObject, GetTextFaceW,
    HDC, HFONT, HGDIOBJ, LOGFONTW, SHIFTJIS_CHARSET, SelectObject,
};

use super::FontCharset;

pub(super) fn select_face(
    requested: &str,
    height: i64,
    bold: bool,
    charset: FontCharset,
) -> io::Result<String> {
    let mut face = LOGFONTW {
        lfHeight: i32::try_from(height).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("font height {height} does not fit a LOGFONT"),
            )
        })?,
        lfWeight: if bold { 700 } else { 400 },
        lfCharSet: match charset {
            FontCharset::Default => DEFAULT_CHARSET,
            FontCharset::ShiftJis => SHIFTJIS_CHARSET,
        },
        // The engine zero-initializes LOGFONT, including width, pitch/family,
        // output/clip precision, quality, and effects. Glyph AA is separate.
        ..LOGFONTW::default()
    };
    for (index, unit) in requested.encode_utf16().enumerate() {
        if unit == 0 || index >= face.lfFaceName.len() - 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "font face does not fit in LOGFONT",
            ));
        }
        face.lfFaceName[index] = unit;
    }
    // Each handle starts null. Drop restores the stock font before deleting
    // the selected font and DC, including after a failed GetTextFace call.
    let mut mapping = Mapping {
        dc: ptr::null_mut(),
        font: ptr::null_mut(),
        old: ptr::null_mut(),
    };
    let mut selected = [0u16; 64];
    // The pointers are either null (the documented compatible DC input) or
    // valid stack arrays of the sizes passed to GDI. Handles stay local.
    let count = unsafe {
        mapping.dc = CreateCompatibleDC(ptr::null_mut());
        if mapping.dc.is_null() {
            return Err(failed("CreateCompatibleDC"));
        }
        mapping.font = CreateFontIndirectW(&face);
        if mapping.font.is_null() {
            return Err(failed("CreateFontIndirectW"));
        }
        mapping.old = SelectObject(mapping.dc, mapping.font);
        if !valid(mapping.old) {
            return Err(failed("SelectObject"));
        }
        GetTextFaceW(mapping.dc, selected.len() as i32, selected.as_mut_ptr())
    };
    let length = selected
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(selected.len());
    if count <= 0 || length == 0 || length == selected.len() {
        return Err(failed("GetTextFaceW"));
    }
    String::from_utf16(&selected[..length]).map_err(io::Error::other)
}

struct Mapping {
    dc: HDC,
    font: HFONT,
    old: HGDIOBJ,
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // Drop owns these handles. old is the stock object returned by GDI.
        unsafe {
            if valid(self.old) {
                SelectObject(self.dc, self.old);
            }
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}

fn valid(object: HGDIOBJ) -> bool {
    !object.is_null() && object as isize != -1
}

fn failed(api: &str) -> io::Error {
    io::Error::other(format!("GDI {api} failed while resolving a font face"))
}
