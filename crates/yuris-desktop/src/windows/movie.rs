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
        #[cfg(any(test, feature = "testing"))]
        testing::assert_hidden_desktop();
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
        let old = frame.rect.get();
        let mut repaint = next.repaint;
        if let Some((rect, visible)) = next.placement
            && frame.rect.replace(next.placement) != next.placement
        {
            // The system keeps the old pixels, which are of the old size.
            repaint |= old.is_none_or(|(old, _)| (old.2, old.3) != (rect.2, rect.3));
            ok(SetWindowPos(
                handle,
                HWND_TOP,
                rect.0,
                rect.1,
                rect.2.max(0),
                rect.3.max(0),
                SWP_NOACTIVATE
                    | if visible {
                        SWP_SHOWWINDOW
                    } else {
                        SWP_HIDEWINDOW
                    },
            ))?;
        }
        if repaint {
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
                        // Until the worker has made the picture again. Smoothing
                        // it here would hold up the window.
                        SetStretchBltMode(dc, COLORONCOLOR);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::testing::on_hidden_desktop;
    use std::sync::Arc;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
    use yuris_host::movie::{MediaTime, MovieSurface, PresentedMovie};

    fn playing(colour: [u8; 4], size: (u32, u32)) -> MoviePlayback {
        let playback = MoviePlayback::new(MediaTime::default(), false, 1, 1.0);
        playback.resize(size);
        playback.play(1);
        playback.queue_video(picture(colour, size));
        playback
    }
    fn picture(colour: [u8; 4], size: (u32, u32)) -> PresentedMovie {
        PresentedMovie {
            pts_ns: 0,
            end_ns: 1,
            surface: Arc::new(MovieSurface {
                size,
                bgra: colour.repeat((size.0 * size.1) as usize),
            }),
        }
    }
    /// What the window and its children put on the screen.
    fn pixel(window: HWND, x: i32, y: i32) -> u32 {
        unsafe {
            let dc = GetDC(window);
            let value = GetPixel(dc, x, y);
            ReleaseDC(window, dc);
            value
        }
    }
    fn fixture(colour: [u8; 4]) -> (Window, MovieWindow, MoviePlayback) {
        let window = Window::open("YU-RIS movie test", (160, 100)).unwrap();
        window.show(true);
        let grey = [90, 90, 90, 255].repeat(160 * 100);
        window.present((160, 100), &grey).unwrap();
        assert!(messages());
        let movie = MovieWindow::open(&window).unwrap();
        let playback = playing(colour, (40, 30));
        movie.configure(playback.clone(), |_, _| (20, 10, 40, 30));
        (window, movie, playback)
    }
    const RED: [u8; 4] = [0, 0, 255, 255];
    const BLUE: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const GREY: u32 = 0x5a5a5a;

    #[test]
    fn a_movie_covers_the_game_without_taking_input_or_focus() {
        on_hidden_desktop(|| unsafe {
            let (window, movie, _playback) = fixture(RED);
            SetFocus(window.handle);
            movie.update().unwrap();
            assert!(messages());
            assert_eq!(GetTopWindow(window.handle), movie.handle);
            assert_eq!(GetFocus(), window.handle);
            assert_eq!(pixel(movie.handle, 0, 0), 0xff);
            assert_eq!(pixel(movie.handle, 39, 29), 0xff);
            assert_eq!(SendMessageW(movie.handle, WM_NCHITTEST, 0, 0), -1);
            let activate = SendMessageW(movie.handle, WM_MOUSEACTIVATE, 0, 0);
            assert_eq!(activate, MA_NOACTIVATE as LRESULT);
            assert_eq!(
                GetWindowLongW(movie.handle, GWL_STYLE) as u32 & WS_TABSTOP,
                0
            );
            let mut rect = RECT::default();
            GetWindowRect(movie.handle, &mut rect);
            assert_eq!((rect.right - rect.left, rect.bottom - rect.top), (40, 30));
            // The game goes on drawing around the movie and not over it.
            window.present((1, 1), &[1, 2, 3, 255]).unwrap();
            assert_eq!(pixel(movie.handle, 20, 15), 0xff);
            assert_eq!(pixel(window.handle, 40, 5), 0x030201);
            InvalidateRect(window.handle, null(), 0);
            assert_eq!(GetUpdateRect(movie.handle, null_mut(), 0), 0);
            // A movie placed later is in front of it.
            let other = MovieWindow::open(&window).unwrap();
            let playback = playing(BLUE, (40, 30));
            other.configure(playback.clone(), |_, _| (20, 10, 40, 30));
            other.update().unwrap();
            assert_eq!(GetTopWindow(window.handle), other.handle);
        });
    }

    #[test]
    fn a_stopped_movie_keeps_its_picture_and_a_released_one_uncovers_the_game() {
        on_hidden_desktop(|| unsafe {
            let (window, movie, playback) = fixture(RED);
            movie.update().unwrap();
            playback.stop();
            movie.update().unwrap();
            InvalidateRect(movie.handle, null(), 1);
            UpdateWindow(movie.handle);
            assert_ne!(IsWindowVisible(movie.handle), 0);
            assert_eq!(pixel(movie.handle, 20, 15), 0xff);
            // A resized movie stretches the picture it has.
            movie.configure(playback.clone(), |_, _| (0, 0, 80, 60));
            movie.update().unwrap();
            assert_eq!(pixel(movie.handle, 79, 59), 0xff);
            playback.retire();
            movie.update().unwrap();
            assert_eq!(IsWindowVisible(movie.handle), 0);
            assert!(messages());
            let mut update = RECT::default();
            let stale = GetUpdateRect(window.handle, &mut update, 0) != 0;
            UpdateWindow(window.handle);
            assert!(stale || pixel(window.handle, 30, 20) == GREY);
            assert_eq!(pixel(window.handle, 30, 20), GREY);
        });
    }

    #[test]
    fn a_resized_movie_is_scaled_as_a_whole() {
        on_hidden_desktop(|| {
            let (_window, movie, playback) = fixture(RED);
            movie.update().unwrap();
            let halves = [RED.repeat(20), BLUE.repeat(20)].concat().repeat(15);
            // The lower half begins green.
            let lower = [GREEN.repeat(20), BLUE.repeat(20)].concat().repeat(15);
            let mut frame = picture(RED, (40, 30));
            frame.surface = Arc::new(MovieSurface {
                size: (40, 30),
                bgra: [halves, lower].concat(),
            });
            playback.queue_video(frame);
            movie.update().unwrap();
            for (size, height) in [(40, 30), (80, 30), (20, 30), (20, 60)] {
                movie.configure(playback.clone(), move |_, _| (0, 0, size, height));
                movie.update().unwrap();
                let at = |x| pixel(movie.handle, x, 5);
                assert_eq!((at(0), at(size / 2 - 1)), (0xff, 0xff), "{size}");
                assert_eq!((at(size / 2), at(size - 1)), (0xff0000, 0xff0000));
                let top = pixel(movie.handle, 1, height / 2 - 1);
                let bottom = pixel(movie.handle, 1, height / 2);
                assert_eq!((top, bottom), (0xff, 0xff00));
            }
        });
    }

    #[test]
    fn timer_messages_alone_show_new_pictures_and_hide_a_released_movie() {
        on_hidden_desktop(|| unsafe {
            let (_window, movie, playback) = fixture(RED);
            SendMessageW(movie.handle, WM_TIMER, 1, 0);
            assert_eq!(pixel(movie.handle, 20, 15), 0xff);
            playback.queue_video(picture(BLUE, (40, 30)));
            SendMessageW(movie.handle, WM_TIMER, 1, 0);
            assert_eq!(pixel(movie.handle, 20, 15), 0xff0000);
            playback.retire();
            SendMessageW(movie.handle, WM_TIMER, 1, 0);
            assert_eq!(IsWindowVisible(movie.handle), 0);
        });
    }

    #[test]
    fn a_minimized_window_keeps_playing_and_either_window_can_close_first() {
        on_hidden_desktop(|| unsafe {
            let (window, movie, playback) = fixture(RED);
            movie.update().unwrap();
            ShowWindow(window.handle, SW_MINIMIZE);
            playback.queue_video(picture(BLUE, (40, 30)));
            movie.update().unwrap();
            assert!(playback.running());
            ShowWindow(window.handle, SW_RESTORE);
            assert!(messages());
            movie.update().unwrap();
            InvalidateRect(movie.handle, null(), 1);
            UpdateWindow(movie.handle);
            assert_eq!(pixel(movie.handle, 20, 15), 0xff0000);
            let child = movie.handle;
            drop(window);
            assert_eq!(IsWindow(child), 0);
            drop(movie);
            assert!(messages());

            let (window, movie, _) = fixture(RED);
            let child = movie.handle;
            drop(movie);
            assert_eq!(IsWindow(child), 0);
            assert!(messages());
            drop(window);
        });
    }

    #[test]
    fn a_resumed_movie_stays_visible_with_its_picture() {
        on_hidden_desktop(|| unsafe {
            let (_window, movie, old) = fixture(RED);
            movie.update().unwrap();
            old.stop();
            let next = MoviePlayback::new(MediaTime::default(), false, 2, 1.0);
            movie.configure(next, |_, _| (20, 10, 40, 30));
            movie.update().unwrap();
            assert_ne!(IsWindowVisible(movie.handle), 0);
            InvalidateRect(movie.handle, null(), 1);
            UpdateWindow(movie.handle);
            assert_eq!(pixel(movie.handle, 20, 15), 0xff);
        });
    }

    #[test]
    fn a_resize_lock_set_while_minimized_holds_the_restored_size() {
        on_hidden_desktop(|| {
            let window = Window::open("YU-RIS movie lock", (320, 200)).unwrap();
            window.show(true);
            window.minimize(true, false);
            window.set_movie_resize_lock(true);
            window.minimize(false, false);
            assert!(messages());
            assert_eq!(window.client_size().unwrap(), (320, 200));
            window.resize_client((400, 300)).unwrap();
            assert_eq!(window.client_size().unwrap(), (320, 200));
            window.set_movie_resize_lock(false);
            window.resize_client((400, 300)).unwrap();
            assert_eq!(window.client_size().unwrap(), (400, 300));
            window.set_movie_resize_lock(true);
            window.resize_client((320, 200)).unwrap();
            assert_eq!(window.client_size().unwrap(), (400, 300));
        });
    }

    #[test]
    fn waiting_for_a_movie_still_paints_runs_timers_and_sees_the_close_button() {
        on_hidden_desktop(|| unsafe {
            let (window, movie, _playback) = fixture(RED);
            let shown = || IsWindowVisible(movie.handle) != 0;
            for _ in 0..200 {
                assert!(messages_but_input());
                std::thread::sleep(std::time::Duration::from_millis(1));
                if shown() {
                    break;
                }
            }
            assert!(shown(), "the movie's own timer did not run");
            let paints = window.events.client_paints.get();
            InvalidateRect(window.handle, null(), 0);
            assert!(messages_but_input());
            assert!(window.events.client_paints.get() > paints);
            PostMessageW(window.handle, WM_CLOSE, 0, 0);
            assert!(messages_but_input());
            assert!(window.close_pending() && window.close_pending());
            assert!(window.take_close() && !window.close_pending());
        });
    }
}
