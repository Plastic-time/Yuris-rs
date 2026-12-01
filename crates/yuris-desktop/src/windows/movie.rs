use super::*;
use std::sync::Arc;
use yuris_host::movie::MovieSurface;

#[derive(Default)]
struct Frame {
    surface: RefCell<Option<Arc<MovieSurface>>>,
}

/// An opaque child above the ordinary canvas. HTTRANSPARENT keeps input on
/// the parent; it never activates or owns a separate message/input loop.
pub struct MovieWindow {
    handle: HWND,
    frame: Box<Frame>,
    rect: Cell<Option<(i32, i32, i32, i32)>>,
}
impl MovieWindow {
    pub fn open(parent: &Window) -> io::Result<Self> {
        let frame = Box::<Frame>::default();
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: w!("YurisMovie"),
                ..WNDCLASSW::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(io::Error::last_os_error());
            }
            let handle = CreateWindowExW(
                WS_EX_NOACTIVATE,
                class.lpszClassName,
                w!(""),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                parent.handle,
                null_mut(),
                instance,
                (&*frame as *const Frame).cast(),
            );
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                handle,
                frame,
                rect: Cell::new(None),
            })
        }
    }
    pub fn present(
        &self,
        rect: (i32, i32, i32, i32),
        surface: Arc<MovieSurface>,
    ) -> io::Result<()> {
        *self.frame.surface.borrow_mut() = Some(surface);
        self.place(rect)?;
        unsafe {
            ok(InvalidateRect(self.handle, null(), 0))?;
            UpdateWindow(self.handle);
        }
        Ok(())
    }
    pub fn place(&self, rect: (i32, i32, i32, i32)) -> io::Result<()> {
        if self.rect.replace(Some(rect)) != Some(rect) {
            unsafe {
                ok(SetWindowPos(
                    self.handle,
                    HWND_TOP,
                    rect.0,
                    rect.1,
                    rect.2.max(0),
                    rect.3.max(0),
                    SWP_NOACTIVATE
                        | if rect.2 > 0 && rect.3 > 0 {
                            SWP_SHOWWINDOW
                        } else {
                            SWP_HIDEWINDOW
                        },
                ))?;
            }
        }
        Ok(())
    }
    pub fn hide(&self) {
        unsafe {
            ShowWindow(self.handle, SW_HIDE);
        }
        self.rect.set(None);
    }
}
impl Drop for MovieWindow {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.handle);
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_NCCREATE => {
                let create = &*(lp as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            }
            WM_NCHITTEST => return HTTRANSPARENT as LRESULT,
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Frame;
                if let Some(data) = data.as_ref()
                    && let Ok(surface) = data.surface.try_borrow()
                    && let Some(surface) = &*surface
                {
                    let mut rect = RECT::default();
                    GetClientRect(hwnd, &mut rect);
                    let info = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: surface.size.0 as i32,
                            biHeight: -(surface.size.1 as i32),
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB,
                            ..BITMAPINFOHEADER::default()
                        },
                        ..BITMAPINFO::default()
                    };
                    StretchDIBits(
                        dc,
                        0,
                        0,
                        rect.right,
                        rect.bottom,
                        0,
                        0,
                        surface.size.0 as i32,
                        surface.size.1 as i32,
                        surface.bgra.as_ptr().cast(),
                        &info,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }
                EndPaint(hwnd, &paint);
                return 0;
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, message, wp, lp)
    }
}
