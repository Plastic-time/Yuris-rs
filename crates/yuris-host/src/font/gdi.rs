use std::{io, ptr};

use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontIndirectW, DEFAULT_CHARSET, DeleteDC, DeleteObject,
    ENUMLOGFONTEXA, EnumFontFamiliesExA, GetDC, GetTextFaceW, HDC, HFONT, HGDIOBJ, LOGFONTA,
    LOGFONTW, ReleaseDC, SHIFTJIS_CHARSET, SelectObject, TEXTMETRICA,
};

use super::FontCharset;

const JAPANESE: u32 = 932;

pub(super) fn ansi_face(face: &[u8], japanese: bool) -> io::Result<String> {
    use windows_sys::Win32::Globalization::CP_ACP;
    let (wide, length) = wide_chars(if japanese { JAPANESE } else { CP_ACP }, face)?;
    String::from_utf16(&wide[..length as usize]).map_err(io::Error::other)
}

pub(super) fn japanese_system() -> bool {
    unsafe { windows_sys::Win32::Globalization::GetACP() == JAPANESE }
}

/// A face name as a LOGFONTA holds it on Japanese Windows: at most 31 bytes.
pub(super) fn japanese_face(name: &str) -> io::Result<Vec<u8>> {
    use windows_sys::Win32::Globalization::WideCharToMultiByte;
    let mut face = Vec::new();
    for character in name.chars() {
        let mut wide = [0u16; 2];
        let wide = character.encode_utf16(&mut wide);
        let mut bytes = [0u8; 4];
        let length = unsafe {
            WideCharToMultiByte(
                JAPANESE,
                0,
                wide.as_ptr(),
                wide.len() as i32,
                bytes.as_mut_ptr(),
                bytes.len() as i32,
                ptr::null(),
                ptr::null_mut(),
            )
        };
        if length == 0 {
            return Err(failed("WideCharToMultiByte"));
        }
        if face.len() + length as usize > 31 {
            break;
        }
        face.extend_from_slice(&bytes[..length as usize]);
    }
    Ok(face)
}

fn wide_chars(code_page: u32, face: &[u8]) -> io::Result<([u16; 32], i32)> {
    use windows_sys::Win32::Globalization::MultiByteToWideChar;
    let mut wide = [0u16; 32];
    let length = unsafe {
        MultiByteToWideChar(
            code_page,
            0,
            face.as_ptr(),
            face.len() as i32,
            wide.as_mut_ptr(),
            wide.len() as i32,
        )
    };
    if length == 0 {
        return Err(failed("MultiByteToWideChar"));
    }
    Ok((wide, length))
}

fn glyph_text(raw: &[u8]) -> io::Result<([u16; 32], i32)> {
    wide_chars(JAPANESE, raw)
}

fn logfont(requested: &str, height: i64, bold: bool, charset: FontCharset) -> io::Result<LOGFONTW> {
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
    Ok(face)
}

pub(super) fn select_face(
    requested: &str,
    height: i64,
    bold: bool,
    charset: FontCharset,
) -> io::Result<String> {
    let mapping = Mapping::new(&logfont(requested, height, bold, charset)?)?;
    let mut selected = [0u16; 64];
    let count = unsafe { GetTextFaceW(mapping.dc, selected.len() as i32, selected.as_mut_ptr()) };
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

impl Mapping {
    fn new(face: &LOGFONTW) -> io::Result<Self> {
        let mut mapping = Self {
            dc: ptr::null_mut(),
            font: ptr::null_mut(),
            old: ptr::null_mut(),
        };
        unsafe {
            mapping.dc = CreateCompatibleDC(ptr::null_mut());
            if mapping.dc.is_null() {
                return Err(failed("CreateCompatibleDC"));
            }
            mapping.font = CreateFontIndirectW(face);
            if mapping.font.is_null() {
                return Err(failed("CreateFontIndirectW"));
            }
            mapping.old = SelectObject(mapping.dc, mapping.font);
            if !valid(mapping.old) {
                return Err(failed("SelectObject (font)"));
            }
        }
        Ok(mapping)
    }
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

use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, GdiFlush, HBITMAP,
    RGBQUAD, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
};

use super::glyph::MonoGlyph;

pub(super) fn raster(
    face: &str,
    width: i64,
    height: i64,
    bold: bool,
    charset: FontCharset,
    bottom_up: bool,
    text: &[u8],
) -> io::Result<MonoGlyph> {
    #[repr(C)]
    struct Info {
        header: BITMAPINFOHEADER,
        palette: [RGBQUAD; 2],
    }
    let side = 32 * (width as usize / 8 + 2);
    let stride = side / 8;
    let mut info = Info {
        header: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side as i32,
            biHeight: if bottom_up {
                side as i32
            } else {
                -(side as i32)
            },
            biPlanes: 1,
            biBitCount: 1,
            biCompression: BI_RGB,
            ..BITMAPINFOHEADER::default()
        },
        palette: [
            RGBQUAD::default(),
            RGBQUAD {
                rgbBlue: 255,
                rgbGreen: 255,
                rgbRed: 255,
                rgbReserved: 0,
            },
        ],
    };
    let mapping = Mapping::new(&logfont(face, height, bold, charset)?)?;
    let mut bitmap = SelectedBitmap {
        mapping: &mapping,
        handle: ptr::null_mut(),
        old: ptr::null_mut(),
    };
    // The script encodes its glyphs as CP932. Calling the ANSI API on
    // a different system code page would reinterpret them before drawing.
    let (wide, length) = glyph_text(text)?;
    let mut bits = ptr::null_mut();
    let mut copied = vec![255; side * stride];
    // The 1-bpp DIB owns side * stride bytes. Its bits remain valid until the
    // selected bitmap goes out of scope, and GdiFlush finishes the draw.
    unsafe {
        bitmap.handle = CreateDIBSection(
            mapping.dc,
            (&raw mut info).cast::<BITMAPINFO>(),
            DIB_RGB_COLORS,
            &mut bits,
            ptr::null_mut(),
            0,
        );
        if bitmap.handle.is_null() || bits.is_null() {
            return Err(failed("CreateDIBSection"));
        }
        bitmap.old = SelectObject(mapping.dc, bitmap.handle);
        if !valid(bitmap.old) {
            return Err(failed("SelectObject (bitmap)"));
        }
        let source = bits.cast::<u8>();
        ptr::write_bytes(source, 255, copied.len());
        SetBkMode(mapping.dc, TRANSPARENT as i32);
        SetTextColor(mapping.dc, 0);
        if TextOutW(mapping.dc, 0, 0, wide.as_ptr(), length) == 0 {
            return Err(failed("TextOutW"));
        }
        GdiFlush();
        for (y, row) in copied.chunks_exact_mut(stride).enumerate() {
            let sy = if bottom_up { side - 1 - y } else { y };
            ptr::copy_nonoverlapping(source.add(sy * stride), row.as_mut_ptr(), stride);
        }
    }
    Ok(MonoGlyph::from_bits(side, copied))
}

struct SelectedBitmap<'a> {
    mapping: &'a Mapping,
    handle: HBITMAP,
    old: HGDIOBJ,
}

impl Drop for SelectedBitmap<'_> {
    fn drop(&mut self) {
        unsafe {
            if valid(self.old) {
                SelectObject(self.mapping.dc, self.old);
            }
            if !self.handle.is_null() {
                DeleteObject(self.handle);
            }
        }
    }
}

/// Each record, and whether it lists the Japanese character set.
pub(super) fn font_catalog() -> io::Result<Vec<(super::FontEntry, bool)>> {
    let screen = ScreenDc(unsafe { GetDC(ptr::null_mut()) });
    if screen.0.is_null() {
        return Err(failed("GetDC"));
    }
    let filter = LOGFONTA {
        lfCharSet: DEFAULT_CHARSET,
        ..LOGFONTA::default()
    };
    let mut count = 0usize;
    // EnumFontFamiliesExA calls back synchronously. Both arguments point
    // to live stack values, and each callback returns before the next.
    unsafe {
        EnumFontFamiliesExA(
            screen.0,
            &filter,
            Some(count_face),
            &mut count as *mut usize as isize,
            0,
        );
    }
    let mut entries = Vec::new();
    entries.try_reserve_exact(count).map_err(io::Error::other)?;
    unsafe {
        EnumFontFamiliesExA(
            screen.0,
            &filter,
            Some(visit_face),
            &mut entries as *mut Vec<(super::FontEntry, bool)> as isize,
            0,
        );
    }
    Ok(entries)
}

struct ScreenDc(HDC);

impl Drop for ScreenDc {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ReleaseDC(ptr::null_mut(), self.0) };
        }
    }
}

unsafe extern "system" fn count_face(
    _: *const LOGFONTA,
    _: *const TEXTMETRICA,
    _: u32,
    data: isize,
) -> i32 {
    unsafe { *(data as *mut usize) += 1 };
    1
}

unsafe extern "system" fn visit_face(
    font: *const LOGFONTA,
    _: *const TEXTMETRICA,
    _: u32,
    data: isize,
) -> i32 {
    // With EnumFontFamiliesExA the LOGFONT starts an ENUMLOGFONTEXA.
    let record = unsafe { &*font.cast::<ENUMLOGFONTEXA>() };
    let entries = unsafe { &mut *(data as *mut Vec<(super::FontEntry, bool)>) };
    let entry = super::FontEntry::ansi(
        &record.elfLogFont.lfFaceName.map(|byte| byte as u8),
        &record.elfScript,
        record.elfLogFont.lfPitchAndFamily,
    );
    entries.push((entry, record.elfLogFont.lfCharSet == SHIFTJIS_CHARSET));
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_bytes_are_decoded_in_the_script_code_page() {
        let (wide, length) = glyph_text(b"\x82\xa0").unwrap();
        assert_eq!(&wide[..length as usize], &[0x3042]);
    }
}
