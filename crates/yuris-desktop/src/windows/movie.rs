use super::*;
use crate::movie::{MovieFrame, MovieRect};
use yuris_host::movie::MoviePlayback;

struct Frame {
    movie: RefCell<MovieFrame>,
    parent: HWND,
    rect: Cell<Option<(MovieRect, bool)>>,
}

/// An opaque child above the ordinary canvas. HTTRANSPARENT keeps input on
/// the parent; it never activates or owns a separate message/input loop.
pub struct MovieWindow {
    handle: HWND,
    frame: Box<Frame>,
}
impl MovieWindow {
    pub fn open(parent: &Window) -> io::Result<Self> {
        let frame = Box::new(Frame {
            movie: RefCell::default(),
            parent: parent.handle,
            rect: Cell::new(None),
        });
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
            if SetTimer(handle, 1, 10, None) == 0 {
                let error = io::Error::last_os_error();
                DestroyWindow(handle);
                return Err(error);
            }
            Ok(Self { handle, frame })
        }
    }
    pub fn configure(
        &self,
        playback: MoviePlayback,
        layout: impl Fn((i32, i32), bool) -> MovieRect + 'static,
    ) {
        self.frame
            .movie
            .borrow_mut()
            .configure(playback, Box::new(layout));
    }
    pub fn update(&self) -> io::Result<()> {
        update(self.handle, &self.frame)
    }
    pub fn hide(&self) {
        unsafe {
            ShowWindow(self.handle, SW_HIDE);
        }
        self.frame.rect.set(None);
    }
}
fn update(handle: HWND, frame: &Frame) -> io::Result<()> {
    unsafe {
        let mut client = RECT::default();
        ok(GetClientRect(frame.parent, &mut client))?;
        let fit = IsZoomed(frame.parent) != 0
            || GetWindowLongW(frame.parent, GWL_STYLE) as u32 & WS_POPUP != 0;
        // Drop all RefCell borrows before a Win32 call can re-enter the window.
        let next = frame
            .movie
            .borrow_mut()
            .update((client.right, client.bottom), fit);
        let rect = next.rect;
        let placement = (rect, next.visible);
        if frame.rect.replace(Some(placement)) != Some(placement) {
            ok(SetWindowPos(
                handle,
                HWND_TOP,
                rect.0,
                rect.1,
                rect.2.max(0),
                rect.3.max(0),
                SWP_NOACTIVATE
                    | if next.visible {
                        SWP_SHOWWINDOW
                    } else {
                        SWP_HIDEWINDOW
                    },
            ))?;
        }
        if next.repaint {
            ok(InvalidateRect(handle, null(), 0))?;
            UpdateWindow(handle);
        }
        Ok(())
    }
}
impl Drop for MovieWindow {
    fn drop(&mut self) {
        unsafe {
            KillTimer(self.handle, 1);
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
            WM_TIMER => {
                let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Frame;
                if let Some(data) = data.as_ref() {
                    let _ = update(hwnd, data);
                }
                return 0;
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Frame;
                let surface = data.as_ref().and_then(|data| {
                    data.movie
                        .try_borrow()
                        .ok()
                        .and_then(|movie| movie.surface.clone())
                });
                if let Some(surface) = surface {
                    let mut rect = RECT::default();
                    GetClientRect(hwnd, &mut rect);
                    if (rect.right, rect.bottom) != (surface.size.0 as i32, surface.size.1 as i32) {
                        // Resize may retain the old image until the worker has a
                        // replacement. Stopped movies retain it indefinitely.
                        SetStretchBltMode(dc, HALFTONE);
                        SetBrushOrgEx(dc, 0, 0, null_mut());
                    }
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
