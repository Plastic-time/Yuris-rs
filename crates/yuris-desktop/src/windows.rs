use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Media::timeGetTime;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyboardState, ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE, VK_F4, VK_F10,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::BOOL;
use windows_sys::w;

use super::Viewport;

#[cfg(test)]
use tests::tracked_fill_rect as FillRect;

struct Image {
    size: (u32, u32),
    bgra: Vec<u8>,
}

struct ClientBuffer {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    size: (i32, i32),
}

impl ClientBuffer {
    fn new(target: HDC, size: (i32, i32)) -> Option<Self> {
        // The surface, its DC and the previous selected bitmap stay together.
        unsafe {
            let dc = CreateCompatibleDC(target);
            if dc.is_null() {
                return None;
            }
            let bitmap = CreateCompatibleBitmap(target, size.0, size.1);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            let previous = SelectObject(dc, bitmap);
            if previous.is_null() {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                previous,
                size,
            })
        }
    }
}

impl Drop for ClientBuffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

#[derive(Clone, Copy)]
struct Drag {
    part: u32,
    origin: POINT,
    last: POINT,
    rect: RECT,
    // Where this drag last left the window. A different rectangle means that
    // something else has moved or resized it since.
    placed: RECT,
    // The drag began on a maximized window.
    zoomed: bool,
}

fn same_rect(a: &RECT, b: &RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

impl Drag {
    fn rect(self, at: POINT, min_width: i32, min_height: i32) -> RECT {
        let dx = at.x - self.origin.x;
        let dy = at.y - self.origin.y;
        let mut rect = self.rect;
        if self.part == HTCAPTION {
            rect.left += dx;
            rect.right += dx;
            rect.top += dy;
            rect.bottom += dy;
            return rect;
        }
        match self.part {
            HTLEFT | HTTOPLEFT | HTBOTTOMLEFT => {
                rect.left = (rect.left + dx).min(rect.right - min_width);
            }
            HTRIGHT | HTTOPRIGHT | HTBOTTOMRIGHT => {
                rect.right = (rect.right + dx).max(rect.left + min_width);
            }
            _ => {}
        }
        match self.part {
            HTTOP | HTTOPLEFT | HTTOPRIGHT => {
                rect.top = (rect.top + dy).min(rect.bottom - min_height);
            }
            HTBOTTOM | HTBOTTOMLEFT | HTBOTTOMRIGHT => {
                rect.bottom = (rect.bottom + dy).max(rect.top + min_height);
            }
            _ => {}
        }
        rect
    }

    // Takes the window out of its maximized state with the cursor at the same
    // proportion of the caption, as the native move loop does.
    unsafe fn restore(&mut self, hwnd: HWND) {
        unsafe {
            ShowWindow(hwnd, SW_RESTORE);
            let mut normal = RECT::default();
            if GetWindowRect(hwnd, &mut normal) == 0 {
                return;
            }
            let (width, height) = (normal.right - normal.left, normal.bottom - normal.top);
            let full = (self.rect.right - self.rect.left).max(1);
            let left = self.last.x - (self.origin.x - self.rect.left) * width / full;
            let top = self.last.y - (self.origin.y - self.rect.top);
            self.origin = self.last;
            self.rect = RECT {
                left,
                top,
                right: left + width,
                bottom: top + height,
            };
        }
    }
}

unsafe fn place(hwnd: HWND, rect: &RECT) {
    unsafe {
        SetWindowPos(
            hwnd,
            null_mut(),
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Sent by the shell to open the system menu. The SDK does not name it.
const WM_POPUPSYSTEMMENU: u32 = 0x313;

fn message_point(lparam: LPARAM) -> POINT {
    POINT {
        x: i32::from(lparam as i16),
        y: i32::from((lparam >> 16) as i16),
    }
}

fn point_message(at: POINT) -> LPARAM {
    (u32::from(at.y as u16) << 16 | u32::from(at.x as u16)) as LPARAM
}

#[derive(Default)]
struct Events {
    close: Cell<bool>,
    script_minimize: Cell<bool>,
    script_maximize: Cell<bool>,
    minimize_requested: Cell<Option<bool>>,
    maximize_requested: Cell<bool>,
    wheel: Cell<i16>,
    key_pressed: Cell<Option<u8>>,
    mouse_pressed: Cell<Option<u8>>,
    buttons: Cell<u8>,
    drag: Cell<Option<Drag>>,
    /// The caption button whose press this window is tracking.
    pressed: Cell<Option<u32>>,
    /// The last screen position read or set.
    mouse: Cell<POINT>,
    cursor: Cell<HCURSOR>,
    hide_cursor: Cell<bool>,
    block_screensaver: Cell<bool>,
    image: RefCell<Option<Image>>,
    client: RefCell<Option<ClientBuffer>>,
    client_dirty: Cell<bool>,
    #[cfg(test)]
    client_blits: Cell<(u32, u32)>,
    #[cfg(test)]
    client_paints: Cell<u32>,
    #[cfg(test)]
    erase_requests: Cell<u32>,
    #[cfg(test)]
    modal_defaults: Cell<Option<u32>>,
}

/// Owns one HWND and its message data on the thread that created it.
pub struct Window {
    handle: HWND,
    events: Box<Events>,
    normal_style: WINDOW_STYLE,
    fullscreen: Option<RECT>,
}

impl Window {
    pub fn open(caption: &str, size: (u32, u32)) -> io::Result<Self> {
        let events = Box::<Events>::default();
        let caption = wide(caption);
        // The registered procedure borrows Events until WM_NCDESTROY. The
        // Box keeps that address stable even when Window moves.
        unsafe {
            if SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null() {
                return Err(io::Error::last_os_error());
            }
            let instance = GetModuleHandleW(null());
            if instance.is_null() {
                return Err(io::Error::last_os_error());
            }
            let class = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: w!("YurisDesktop"),
                ..WNDCLASSW::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(io::Error::last_os_error());
            }
            let style = WS_OVERLAPPEDWINDOW & !WS_THICKFRAME;
            let mut work = RECT::default();
            ok(SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                (&mut work as *mut RECT).cast(),
                0,
            ))?;
            let border = outer_size((0, 0), style)?;
            let available = (
                work.right - work.left - border.0,
                work.bottom - work.top - border.1,
            );
            let size = Viewport::fit(size, available).map_or(size, |fit| {
                (size.0.min(fit.width as u32), size.1.min(fit.height as u32))
            });
            let outer = outer_size(size, style)?;
            let x = work.left + ((work.right - work.left) - outer.0) / 2;
            let y = work.top + ((work.bottom - work.top) - outer.1) / 2;
            let handle = CreateWindowExW(
                0,
                class.lpszClassName,
                caption.as_ptr(),
                style,
                x,
                y,
                outer.0,
                outer.1,
                null_mut(),
                null_mut(),
                instance,
                (&*events as *const Events).cast(),
            );
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            events.cursor.set(class.hCursor);
            Ok(Self {
                handle,
                events,
                normal_style: style,
                fullscreen: None,
            })
        }
    }

    pub fn client_size(&self) -> io::Result<(i32, i32)> {
        let rect = self.rect(true)?;
        Ok((rect.right - rect.left, rect.bottom - rect.top))
    }

    pub fn position(&self) -> io::Result<(i32, i32)> {
        let rect = self.rect(false)?;
        Ok((rect.left, rect.top))
    }

    fn rect(&self, client: bool) -> io::Result<RECT> {
        let mut rect = RECT::default();
        // Both calls initialise the supplied RECT for this live window.
        unsafe {
            ok(if client {
                GetClientRect(self.handle, &mut rect)
            } else {
                GetWindowRect(self.handle, &mut rect)
            })?;
        }
        Ok(rect)
    }

    pub fn show(&self, visible: bool) {
        // ShowWindow's return value describes the previous visibility.
        if self.visible() != visible {
            unsafe {
                ShowWindow(self.handle, if visible { SW_SHOW } else { SW_HIDE });
            }
        }
    }

    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.handle) != 0 }
    }

    pub fn activate(&self) {
        if !self.active() {
            unsafe {
                SetForegroundWindow(self.handle);
                SetFocus(self.handle);
            }
        }
    }

    pub fn active(&self) -> bool {
        unsafe { GetForegroundWindow() == self.handle }
    }

    pub fn minimized(&self) -> bool {
        unsafe { IsIconic(self.handle) != 0 }
    }

    pub fn maximized(&self) -> bool {
        unsafe { IsZoomed(self.handle) != 0 }
    }

    pub fn minimize(&self, enabled: bool, hide: bool) {
        if self.minimized() != enabled {
            unsafe {
                ShowWindow(self.handle, if enabled { SW_MINIMIZE } else { SW_RESTORE });
            }
        }
        if enabled && hide {
            self.show(false);
        }
    }

    pub fn set_maximize_mode(&self, native: bool) {
        self.events.script_maximize.set(!native);
    }

    pub fn set_minimize_mode(&self, native: bool) {
        self.events.script_minimize.set(!native);
    }

    pub fn toggle_maximize(&self) -> io::Result<()> {
        let command = if self.maximized() {
            SC_RESTORE
        } else {
            SC_MAXIMIZE
        };
        unsafe {
            ok(PostMessageW(
                self.handle,
                WM_SYSCOMMAND,
                command as usize,
                0,
            ))
        }
    }

    pub fn take_maximize(&self) -> bool {
        self.events.maximize_requested.replace(false)
    }

    /// The recorded value says whether the script blocked the Win32 action.
    pub fn take_minimize(&self) -> Option<bool> {
        self.events.minimize_requested.take()
    }

    pub fn set_caption(&self, caption: &str) -> io::Result<()> {
        let caption = wide(caption);
        unsafe { ok(SetWindowTextW(self.handle, caption.as_ptr())) }
    }

    pub fn move_to(&self, (x, y): (i32, i32)) -> io::Result<()> {
        if self.position()? == (x, y) {
            return Ok(());
        }
        unsafe {
            ok(SetWindowPos(
                self.handle,
                null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            ))
        }
    }

    pub fn resize_client(&self, size: (u32, u32)) -> io::Result<()> {
        if self.fullscreen.is_some()
            || self.maximized()
            || self.client_size()? == (size.0 as i32, size.1 as i32)
        {
            return Ok(());
        }
        unsafe {
            let (w, h) = outer_size(size, self.normal_style)?;
            ok(SetWindowPos(
                self.handle,
                null_mut(),
                0,
                0,
                w,
                h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            ))
        }
    }

    pub fn set_resizable(&mut self, enabled: bool) -> io::Result<()> {
        self.set_style_flag(WS_THICKFRAME, enabled)
    }

    pub fn set_maximize_button(&mut self, enabled: bool) -> io::Result<()> {
        self.set_style_flag(WS_MAXIMIZEBOX, enabled)
    }

    fn set_style_flag(&mut self, bit: WINDOW_STYLE, enabled: bool) -> io::Result<()> {
        let flag = if enabled { bit } else { 0 };
        if self.normal_style & bit == flag {
            return Ok(());
        }
        self.normal_style = (self.normal_style & !bit) | flag;
        if self.fullscreen.is_none() {
            unsafe {
                let current = GetWindowLongW(self.handle, GWL_STYLE) as WINDOW_STYLE;
                SetWindowLongW(self.handle, GWL_STYLE, ((current & !bit) | flag) as i32);
                ok(SetWindowPos(
                    self.handle,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                ))?;
            }
        }
        Ok(())
    }

    fn monitor(&self) -> io::Result<MONITORINFOEXW> {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        unsafe {
            let monitor = MonitorFromWindow(self.handle, MONITOR_DEFAULTTONEAREST);
            ok(GetMonitorInfoW(monitor, &mut info.monitorInfo))?;
        }
        Ok(info)
    }

    pub fn work_size(&self) -> io::Result<(u32, u32)> {
        let work = self.monitor()?.monitorInfo.rcWork;
        Ok((
            (work.right - work.left).max(1) as u32,
            (work.bottom - work.top).max(1) as u32,
        ))
    }

    pub fn display_number(&self) -> io::Result<i64> {
        let name = self.monitor()?.szDevice;
        let mut device = DISPLAY_DEVICEW {
            cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
            ..DISPLAY_DEVICEW::default()
        };
        for index in 0.. {
            if unsafe { EnumDisplayDevicesW(null(), index, &mut device, 0) } == 0 {
                break;
            }
            if device.DeviceName == name {
                return Ok(i64::from(index));
            }
        }
        Err(io::Error::other(
            "could not match window monitor to a display device",
        ))
    }

    pub fn fullscreen(&self) -> bool {
        self.fullscreen.is_some()
    }

    pub fn set_fullscreen(&mut self, enabled: bool) -> io::Result<()> {
        if self.fullscreen() == enabled {
            return Ok(());
        }
        let (rect, style) = if enabled {
            let monitor = self.monitor()?.monitorInfo.rcMonitor;
            self.fullscreen = Some(self.rect(false)?);
            (monitor, WS_POPUP)
        } else if let Some(normal) = self.fullscreen.take() {
            (normal, self.normal_style)
        } else {
            return Ok(());
        };
        unsafe {
            SetWindowLongW(
                self.handle,
                GWL_STYLE,
                (style | if self.visible() { WS_VISIBLE } else { 0 }) as i32,
            );
            ok(SetWindowPos(
                self.handle,
                null_mut(),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            ))
        }
    }

    pub fn set_order(&self, order: i64, main: Option<&Self>) -> io::Result<()> {
        let after = match order {
            0 => HWND_NOTOPMOST,
            1 => HWND_TOPMOST,
            2 => HWND_BOTTOM,
            3 => {
                main.ok_or_else(|| io::Error::other("WINDOW Z=3 needs a main window"))?
                    .handle
            }
            _ => return Err(io::Error::other("WINDOW Z must be 0 through 3")),
        };
        unsafe {
            ok(SetWindowPos(
                self.handle,
                after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            ))
        }
    }

    pub fn take_close(&self) -> bool {
        self.events.close.replace(false)
    }

    pub fn take_wheel(&self) -> i16 {
        self.events.wheel.replace(0)
    }

    pub fn take_key(&self) -> Option<u8> {
        self.events.key_pressed.take()
    }

    pub fn take_button(&self) -> Option<u8> {
        self.events.mouse_pressed.take()
    }

    pub fn mouse_position(&self) -> io::Result<(i32, i32)> {
        let mut point = POINT::default();
        unsafe {
            // Another desktop can own the input: the lock screen, the UAC
            // prompt. The engine ignores the failure, and so does the loop.
            if GetCursorPos(&mut point) == 0 {
                point = self.events.mouse.get();
            }
            self.events.mouse.set(point);
            ok(ScreenToClient(self.handle, &mut point))?;
        }
        Ok((point.x, point.y))
    }

    pub fn set_mouse_position(&self, (x, y): (i32, i32)) -> io::Result<()> {
        let mut point = POINT { x, y };
        unsafe {
            ok(ClientToScreen(self.handle, &mut point))?;
            SetCursorPos(point.x, point.y);
        }
        self.events.mouse.set(point);
        Ok(())
    }

    pub fn buttons(&self) -> u8 {
        self.events.buttons.get()
    }

    pub fn set_cursor_shape(&self, index: usize) -> io::Result<()> {
        const SHAPES: [windows_sys::core::PCWSTR; 14] = [
            IDC_ARROW,
            IDC_IBEAM,
            IDC_WAIT,
            IDC_CROSS,
            IDC_UPARROW,
            IDC_SIZENWSE,
            IDC_SIZENESW,
            IDC_SIZEWE,
            IDC_SIZENS,
            IDC_SIZEALL,
            IDC_NO,
            IDC_HAND,
            IDC_APPSTARTING,
            IDC_HELP,
        ];
        let shape = *SHAPES
            .get(index)
            .ok_or_else(|| io::Error::other("MOUSE CURSOR must be 0 through 13"))?;
        let handle = unsafe { LoadCursorW(null_mut(), shape) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        self.events.cursor.set(handle);
        self.update_cursor();
        Ok(())
    }

    pub fn hide_cursor(&self, hide: bool) {
        if self.events.hide_cursor.replace(hide) != hide {
            self.update_cursor();
        }
    }

    fn update_cursor(&self) {
        let mut point = POINT::default();
        unsafe {
            if GetCursorPos(&mut point) != 0
                && WindowFromPoint(point) == self.handle
                && ScreenToClient(self.handle, &mut point) != 0
                && let Ok(size) = self.client_size()
                && (0..size.0).contains(&point.x)
                && (0..size.1).contains(&point.y)
            {
                SetCursor(cursor(&self.events));
            }
        }
    }

    pub fn allow_screensaver(&self, allow: bool) {
        self.events.block_screensaver.set(!allow);
    }

    pub fn flash(&self, count: u32, interval: u32) {
        let info = FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd: self.handle,
            dwFlags: if count == 0 { FLASHW_STOP } else { FLASHW_ALL },
            uCount: count,
            dwTimeout: interval,
        };
        unsafe {
            FlashWindowEx(&info);
        }
    }

    pub fn dialog(&self, text: &str, caption: &str, buttons: u32) -> i32 {
        let text = wide(text);
        let caption = wide(caption);
        // The API reads both NUL-terminated buffers for this synchronous call.
        unsafe { MessageBoxW(self.handle, text.as_ptr(), caption.as_ptr(), buttons) }
    }

    pub fn present(&self, size: (u32, u32), rgba: &[u8]) -> io::Result<()> {
        if size.0 == 0
            || size.1 == 0
            || size.0 > i32::MAX as u32
            || size.1 > i32::MAX as u32
            || u64::from(size.0) * u64::from(size.1) != (rgba.len() / 4) as u64
            || !rgba.len().is_multiple_of(4)
        {
            return Err(io::Error::other("invalid RGBA frame for the window"));
        }
        {
            let mut cached = self.events.image.borrow_mut();
            let mut first = Image {
                size,
                bgra: Vec::new(),
            };
            let image = cached.as_mut().unwrap_or(&mut first);
            image
                .bgra
                .try_reserve_exact(rgba.len().saturating_sub(image.bgra.len()))
                .map_err(io::Error::other)?;
            image.size = size;
            image.bgra.clear();
            for &[r, g, b, _] in rgba.as_chunks::<4>().0 {
                image.bgra.extend_from_slice(&[b, g, r, 0]);
            }
            if cached.is_none() {
                *cached = Some(first);
            }
            self.events.client_dirty.set(true);
        }
        // UpdateWindow may call the procedure immediately after the borrow is released.
        unsafe {
            ok(InvalidateRect(self.handle, null(), 0))?;
            UpdateWindow(self.handle);
        }
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // Destruction completes before the Box storing GWLP_USERDATA is freed.
        unsafe {
            DestroyWindow(self.handle);
        }
    }
}

pub fn messages() -> bool {
    let mut msg = MSG::default();
    // The window owner drains this thread's message queue.
    unsafe {
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_QUIT {
                return false;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

pub fn keyboard() -> io::Result<[bool; 256]> {
    let mut keys = [0u8; 256];
    unsafe {
        ok(GetKeyboardState(keys.as_mut_ptr()))?;
    }
    Ok(keys.map(|key| key & 0x80 != 0))
}

pub fn system_time() -> i64 {
    unsafe { i64::from(timeGetTime()) }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn ok(result: BOOL) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

unsafe fn outer_size((w, h): (u32, u32), style: WINDOW_STYLE) -> io::Result<(i32, i32)> {
    let mut rect = RECT {
        right: i32::try_from(w).map_err(io::Error::other)?,
        bottom: i32::try_from(h).map_err(io::Error::other)?,
        ..RECT::default()
    };
    unsafe {
        ok(AdjustWindowRectEx(&mut rect, style, 0, 0))?;
    }
    Ok((rect.right - rect.left, rect.bottom - rect.top))
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // WM_NCCREATE receives the live Box from CreateWindowExW. Every later
    // callback uses that same pointer until the HWND is destroyed.
    unsafe {
        if msg == WM_NCCREATE {
            let creation = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, creation.lpCreateParams as isize);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Events;
        if let Some(events) = ptr.as_ref() {
            match msg {
                WM_CLOSE => {
                    events.close.set(true);
                    return 0;
                }
                WM_SETCURSOR if lparam as u16 == HTCLIENT as u16 => {
                    SetCursor(cursor(events));
                    return 1;
                }
                // The default answer leaves a caption press unactivated and
                // counts on the native move loop to activate the window.
                WM_MOUSEACTIVATE if lparam as u16 == HTCAPTION as u16 => {
                    return MA_ACTIVATE as LRESULT;
                }
                // The game loop owns the message pump. Win32 system menus
                // and native move/size loops would suspend its rounds.
                WM_SYSCOMMAND
                    if matches!(
                        (wparam as u32) & 0xfff0,
                        SC_KEYMENU | SC_MOUSEMENU | SC_MOVE | SC_SIZE
                    ) =>
                {
                    return 0;
                }
                WM_SYSCOMMAND => match (wparam as u32) & 0xfff0 {
                    SC_MAXIMIZE => {
                        events.maximize_requested.set(true);
                        if events.script_maximize.get() {
                            return 0;
                        }
                    }
                    SC_MINIMIZE => {
                        let blocked = events.script_minimize.get();
                        events.minimize_requested.set(Some(blocked));
                        if blocked {
                            return 0;
                        }
                    }
                    SC_SCREENSAVE | SC_MONITORPOWER if events.block_screensaver.get() => return 0,
                    _ => {}
                },
                WM_MOUSEWHEEL => {
                    events.wheel.set((wparam >> 16) as i16);
                    return 0;
                }
                WM_KEYDOWN
                    if wparam == usize::from(VK_ESCAPE)
                        && let Some(drag) = events.drag.take() =>
                {
                    if GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                    if drag.zoomed {
                        ShowWindow(hwnd, SW_MAXIMIZE);
                    } else {
                        place(hwnd, &drag.rect);
                    }
                    return 0;
                }
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    events.key_pressed.set(u8::try_from(wparam).ok());
                    if msg == WM_SYSKEYDOWN {
                        if wparam == usize::from(VK_F4) && lparam & (1 << 29) != 0 {
                            events.close.set(true);
                        }
                        return 0;
                    }
                    if wparam == usize::from(VK_F10) {
                        return 0;
                    }
                }
                WM_SYSKEYUP | WM_SYSCHAR => return 0,
                WM_KEYUP if wparam == usize::from(VK_F10) => return 0,
                WM_NCRBUTTONDOWN | WM_NCRBUTTONUP | WM_NCRBUTTONDBLCLK | WM_CONTEXTMENU
                | WM_POPUPSYSTEMMENU => return 0,
                WM_NCLBUTTONDOWN if wparam as u32 == HTSYSMENU => return 0,
                WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK
                    if matches!(wparam as u32, HTCLOSE | HTMINBUTTON | HTMAXBUTTON) =>
                {
                    let part = wparam as u32;
                    if caption_command(hwnd, part).is_some() {
                        events.drag.set(None);
                        events.pressed.set(Some(part));
                        SetCapture(hwnd);
                    }
                    return 0;
                }
                WM_LBUTTONUP if let Some(part) = events.pressed.take() => {
                    if GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                    let mut at = message_point(lparam);
                    if ClientToScreen(hwnd, &mut at) != 0
                        && SendMessageW(hwnd, WM_NCHITTEST, 0, point_message(at)) == part as isize
                        && let Some(command) = caption_command(hwnd, part)
                    {
                        PostMessageW(hwnd, WM_SYSCOMMAND, command as usize, point_message(at));
                    }
                    return 0;
                }
                WM_NCLBUTTONDOWN if matches!(wparam as u32, HTCAPTION | HTLEFT..=HTBOTTOMRIGHT) => {
                    let mut rect = RECT::default();
                    let zoomed = IsZoomed(hwnd) != 0;
                    if (!zoomed || wparam as u32 == HTCAPTION)
                        && IsIconic(hwnd) == 0
                        && GetWindowRect(hwnd, &mut rect) != 0
                    {
                        let origin = message_point(lparam);
                        events.drag.set(Some(Drag {
                            part: wparam as u32,
                            origin,
                            last: origin,
                            rect,
                            placed: rect,
                            zoomed,
                        }));
                        SetCapture(hwnd);
                    }
                    return 0;
                }
                WM_MOUSEMOVE if let Some(mut drag) = events.drag.get() => {
                    let mut actual = RECT::default();
                    if GetWindowRect(hwnd, &mut actual) == 0 || !same_rect(&actual, &drag.placed) {
                        events.drag.set(None);
                        if GetCapture() == hwnd {
                            ReleaseCapture();
                        }
                        return 0;
                    }
                    let mut cursor = message_point(lparam);
                    if ClientToScreen(hwnd, &mut cursor) != 0
                        && (cursor.x, cursor.y) != (drag.last.x, drag.last.y)
                    {
                        drag.last = cursor;
                        if drag.zoomed && IsZoomed(hwnd) != 0 {
                            if (cursor.x - drag.origin.x).abs() <= GetSystemMetrics(SM_CXDRAG)
                                && (cursor.y - drag.origin.y).abs() <= GetSystemMetrics(SM_CYDRAG)
                            {
                                return 0;
                            }
                            drag.restore(hwnd);
                        }
                        events.drag.set(Some(drag));
                        let rect = drag.rect(
                            cursor,
                            GetSystemMetrics(SM_CXMINTRACK),
                            GetSystemMetrics(SM_CYMINTRACK),
                        );
                        place(hwnd, &rect);
                        // Read it back: the system may apply its own limits.
                        if let Some(mut drag) = events.drag.get()
                            && GetWindowRect(hwnd, &mut actual) != 0
                        {
                            drag.placed = actual;
                            events.drag.set(Some(drag));
                        }
                    }
                    return 0;
                }
                WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN
                | WM_MBUTTONUP | WM_MBUTTONDBLCLK
                    if events.drag.get().is_some() || events.pressed.get().is_some() =>
                {
                    return 0;
                }
                WM_LBUTTONUP if events.drag.take().is_some() => {
                    if GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                    return 0;
                }
                WM_KILLFOCUS | WM_CANCELMODE => {
                    let tracked = events.drag.take().is_some() | events.pressed.take().is_some();
                    if tracked && GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                    events.buttons.set(0);
                }
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK
                | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK => {
                    let button = match msg {
                        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => 1,
                        WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => 2,
                        _ => 4,
                    };
                    events.buttons.set(events.buttons.get() | button);
                    events.mouse_pressed.set(Some(button));
                    SetCapture(hwnd);
                }
                WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                    let button = match msg {
                        WM_LBUTTONUP => 1,
                        WM_RBUTTONUP => 2,
                        _ => 4,
                    };
                    events.buttons.set(events.buttons.get() & !button);
                    if events.buttons.get() == 0 {
                        ReleaseCapture();
                    }
                }
                // Capturing the mouse again reports this window as the new owner.
                WM_CAPTURECHANGED if lparam as HWND != hwnd => {
                    events.drag.set(None);
                    events.pressed.set(None);
                    events.buttons.set(0);
                }
                WM_SIZE => {
                    InvalidateRect(hwnd, null(), 0);
                }
                WM_ERASEBKGND => {
                    #[cfg(test)]
                    events.erase_requests.set(events.erase_requests.get() + 1);
                    return 1;
                }
                WM_PAINT => {
                    #[cfg(test)]
                    events.client_paints.set(events.client_paints.get() + 1);
                    paint(hwnd, events);
                    return 0;
                }
                WM_PRINTCLIENT => {
                    paint_client(hwnd, wparam as HDC, events);
                    return 0;
                }
                WM_NCDESTROY => {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                _ => {}
            }
            // A regression must report entry to the native modal loop instead
            // of letting DefWindowProc block the test thread.
            #[cfg(test)]
            if let Some(count) = events.modal_defaults.get()
                && (matches!(msg, WM_SYSKEYDOWN | WM_SYSKEYUP | WM_NCLBUTTONDOWN)
                    || matches!(msg, WM_NCRBUTTONDOWN..=WM_NCRBUTTONDBLCLK)
                    || matches!(
                        msg,
                        WM_NCLBUTTONDBLCLK | WM_CONTEXTMENU | WM_POPUPSYSTEMMENU | WM_SYSCHAR
                    )
                    || matches!(msg, WM_KEYDOWN | WM_KEYUP) && wparam == usize::from(VK_F10)
                    || msg == WM_SYSCOMMAND
                        && matches!(
                            wparam as u32 & 0xfff0,
                            SC_KEYMENU
                                | SC_MOUSEMENU
                                | SC_MOVE
                                | SC_SIZE
                                | SC_MINIMIZE
                                | SC_MAXIMIZE
                        ))
            {
                events.modal_defaults.set(Some(count + 1));
                return 0;
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

// The command behind a caption button, if the window has it enabled.
fn caption_command(hwnd: HWND, part: u32) -> Option<u32> {
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as WINDOW_STYLE;
    match part {
        HTCLOSE => Some(SC_CLOSE),
        HTMINBUTTON if style & WS_MINIMIZEBOX != 0 => Some(SC_MINIMIZE),
        HTMAXBUTTON if style & WS_MAXIMIZEBOX != 0 => Some(if unsafe { IsZoomed(hwnd) } != 0 {
            SC_RESTORE
        } else {
            SC_MAXIMIZE
        }),
        _ => None,
    }
}

fn cursor(events: &Events) -> HCURSOR {
    if events.hide_cursor.get() {
        null_mut()
    } else {
        events.cursor.get()
    }
}

unsafe fn paint(hwnd: HWND, events: &Events) {
    let mut paint = PAINTSTRUCT::default();
    unsafe {
        let dc = BeginPaint(hwnd, &mut paint);
        paint_client(hwnd, dc, events);
        EndPaint(hwnd, &paint);
    }
}

unsafe fn paint_client(hwnd: HWND, dc: HDC, events: &Events) {
    let mut rect = RECT::default();
    unsafe {
        if dc.is_null() || GetClientRect(hwnd, &mut rect) == 0 {
            return;
        }
        let size = (rect.right - rect.left, rect.bottom - rect.top);
        if size.0 <= 0 || size.1 <= 0 {
            return;
        }
        let (Ok(cached), Ok(mut buffer)) =
            (events.image.try_borrow(), events.client.try_borrow_mut())
        else {
            return;
        };
        if buffer.as_ref().is_none_or(|buffer| buffer.size != size) {
            let Some(replacement) = ClientBuffer::new(dc, size) else {
                return;
            };
            *buffer = Some(replacement);
            events.client_dirty.set(true);
        }
        let Some(buffer) = buffer.as_ref() else {
            return;
        };
        if events.client_dirty.get() {
            if FillRect(buffer.dc, &rect, GetStockObject(BLACK_BRUSH)) == 0 {
                return;
            }
            if let Some(image) = cached.as_ref() {
                let Some(view) = Viewport::fit(image.size, size) else {
                    return;
                };
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: image.size.0 as i32,
                        biHeight: -(image.size.1 as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        ..BITMAPINFOHEADER::default()
                    },
                    ..BITMAPINFO::default()
                };
                let drawn = StretchDIBits(
                    buffer.dc,
                    view.x,
                    view.y,
                    view.width,
                    view.height,
                    0,
                    0,
                    image.size.0 as i32,
                    image.size.1 as i32,
                    image.bgra.as_ptr().cast::<c_void>(),
                    &info,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                if drawn <= 0 {
                    return;
                }
            }
            events.client_dirty.set(false);
        }
        // The window sees one copy of the completed client, including its
        // bars. A failed borrow or composition leaves the previous frame up.
        let copied = BitBlt(dc, 0, 0, size.0, size.1, buffer.dc, 0, 0, SRCCOPY);
        #[cfg(test)]
        if copied != 0 {
            let (with_image, blank) = events.client_blits.get();
            events.client_blits.set(if cached.is_some() {
                (with_image + 1, blank)
            } else {
                (with_image, blank + 1)
            });
        }
        #[cfg(not(test))]
        let _ = copied;
    }
}

/// Helpers for tests, also those of other crates.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use super::*;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateDesktopW(
            name: *const u16,
            device: *const c_void,
            mode: *const c_void,
            flags: u32,
            access: u32,
            security: *const c_void,
        ) -> *mut c_void;
        fn SetThreadDesktop(desktop: *mut c_void) -> BOOL;
    }

    #[link(name = "imm32")]
    unsafe extern "system" {
        fn ImmDisableIME(thread: u32) -> BOOL;
    }

    /// Shown fixtures live on a desktop nobody switches to, so a test run
    /// neither flashes on the user's screen nor takes the focus. A thread can
    /// change its desktop only before it has a window, and only once: Win32
    /// may keep the first desktop busy after its windows are gone.
    pub fn use_hidden_desktop() {
        thread_local! {
            static MOVED: Cell<bool> = const { Cell::new(false) };
        }
        if MOVED.replace(true) {
            return;
        }
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = wide(&format!("yuris-tests-{}-{next}", std::process::id()));
        unsafe {
            let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, 0x01ff, null());
            assert!(!desktop.is_null(), "{}", io::Error::last_os_error());
            ok(SetThreadDesktop(desktop)).unwrap();
            // Activating a window there can block in the input method.
            ImmDisableIME(0);
        }
    }

    /// Sends what the minimize button of the caption sends.
    pub fn press_minimize(window: &Window) {
        unsafe {
            SendMessageW(window.handle, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::use_hidden_desktop;
    use super::*;

    thread_local! {
        static WINDOW_FILLS: Cell<(HWND, u32)> = const { Cell::new((null_mut(), 0)) };
    }

    // Observe the DC that receives each fill at the GDI call boundary. A
    // sample taken before BitBlt would miss a later write to the same DC.
    pub(super) unsafe fn tracked_fill_rect(dc: HDC, rect: *const RECT, brush: HBRUSH) -> i32 {
        WINDOW_FILLS.with(|fills| {
            let (window, count) = fills.get();
            if !window.is_null() && unsafe { WindowFromDC(dc) } == window {
                fills.set((window, count + 1));
            }
        });
        unsafe { windows_sys::Win32::Graphics::Gdi::FillRect(dc, rect, brush) }
    }

    fn packed(x: i32, y: i32) -> LPARAM {
        ((y as u16 as u32) << 16 | x as u16 as u32) as isize
    }

    fn press_caption(window: &Window) {
        let (x, y) = window.position().unwrap();
        unsafe {
            SendMessageW(
                window.handle,
                WM_NCLBUTTONDOWN,
                HTCAPTION as usize,
                packed(x + 100, y + 16),
            );
        }
        assert!(window.events.drag.get().is_some());
        assert_eq!(unsafe { GetCapture() }, window.handle);
    }

    fn drag_to(window: &Window, x: i32, y: i32) {
        unsafe {
            SendMessageW(window.handle, WM_MOUSEMOVE, 1, packed(x, y));
        }
    }

    // The lock screen and the UAC prompt deny the cursor in the same way.
    #[test]
    fn the_last_cursor_position_stands_in_while_another_desktop_has_the_input() {
        use_hidden_desktop();
        let window = Window::open("YU-RIS cursor desktop test", (320, 200)).unwrap();
        assert_eq!(unsafe { GetCursorPos(&mut POINT::default()) }, 0);
        let (x, y) = window.position().unwrap();
        let mut origin = POINT { x: 0, y: 0 };
        assert_ne!(unsafe { ClientToScreen(window.handle, &mut origin) }, 0);
        assert_eq!(window.mouse_position().unwrap(), (-origin.x, -origin.y));
        window.set_mouse_position((70, 40)).unwrap();
        assert_eq!(window.mouse_position().unwrap(), (70, 40));
        // It stays where it was on the screen, not in the window.
        window.move_to((x + 10, y + 5)).unwrap();
        assert_eq!(window.mouse_position().unwrap(), (60, 35));
    }

    #[test]
    fn caption_press_activates_the_window() {
        let window = Window::open("YU-RIS caption activation test", (320, 200)).unwrap();
        // The default answer for the caption is MA_NOACTIVATE: it counts on
        // the native move loop, which this window does not enter.
        for hit in [HTCAPTION, HTCLIENT, HTRIGHT] {
            let answer = unsafe {
                SendMessageW(
                    window.handle,
                    WM_MOUSEACTIVATE,
                    window.handle as usize,
                    packed(hit as i32, WM_LBUTTONDOWN as i32),
                )
            };
            assert_eq!(answer, MA_ACTIVATE as isize, "hit test {hit}");
        }
    }

    #[test]
    fn caption_drag_stops_when_the_script_changes_the_window() {
        use_hidden_desktop();
        let open = || {
            let window = Window::open("YU-RIS drag ownership test", (320, 200)).unwrap();
            window.show(true);
            window
        };

        // Without a change from outside, the drag keeps moving the window.
        let window = open();
        let (x, y) = window.position().unwrap();
        press_caption(&window);
        for step in 1..=2 {
            let mut at = POINT {
                x: x + 100 + step * 10,
                y: y + 16 + step * 5,
            };
            assert_ne!(unsafe { ScreenToClient(window.handle, &mut at) }, 0);
            drag_to(&window, at.x, at.y);
            assert_eq!(window.position().unwrap(), (x + step * 10, y + step * 5));
        }
        assert_eq!(window.client_size().unwrap(), (320, 200));

        let mut window = open();
        press_caption(&window);
        window.set_fullscreen(true).unwrap();
        let full = (window.position().unwrap(), window.client_size().unwrap());
        drag_to(&window, 50, 50);
        assert_eq!(
            (window.position().unwrap(), window.client_size().unwrap()),
            full
        );
        assert!(window.events.drag.get().is_none());

        let window = open();
        press_caption(&window);
        unsafe { ShowWindow(window.handle, SW_MAXIMIZE) };
        assert!(window.maximized());
        let full = window.client_size().unwrap();
        drag_to(&window, 50, 50);
        assert_eq!(window.client_size().unwrap(), full);

        for size in [(640, 200), (320, 400)] {
            let window = open();
            press_caption(&window);
            window.resize_client(size).unwrap();
            let before = (window.position().unwrap(), window.client_size().unwrap());
            drag_to(&window, 50, 50);
            assert_eq!(
                (window.position().unwrap(), window.client_size().unwrap()),
                before
            );
            assert!(window.events.drag.get().is_none());
        }
    }

    #[test]
    fn a_second_button_neither_ends_a_drag_nor_releases_the_first() {
        use_hidden_desktop();
        let window = Window::open("YU-RIS second button test", (320, 200)).unwrap();
        window.show(true);
        let send = |msg| unsafe {
            SendMessageW(window.handle, msg, 0, packed(20, 20));
        };
        send(WM_LBUTTONDOWN);
        assert_eq!(window.take_button(), Some(1));
        send(WM_RBUTTONDOWN);
        assert_eq!(window.buttons(), 3);
        assert_eq!(window.take_button(), Some(2));
        send(WM_RBUTTONUP);
        assert_eq!(window.buttons(), 1);
        send(WM_LBUTTONUP);
        assert_eq!(window.buttons(), 0);

        press_caption(&window);
        for msg in [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP] {
            send(msg);
            assert!(window.events.drag.get().is_some(), "{msg:#x}");
            assert_eq!((window.buttons(), window.take_button()), (0, None));
        }
        send(WM_LBUTTONUP);
        assert!(window.events.drag.get().is_none());

        assert!(unsafe { GetCapture() }.is_null());

        // A button held since before the drag does not keep it alive.
        send(WM_RBUTTONDOWN);
        press_caption(&window);
        send(WM_LBUTTONUP);
        assert!(window.events.drag.get().is_none());
        assert_eq!(window.take_button(), Some(2));
        window.events.buttons.set(0);

        // Losing the capture to another window still ends both.
        let other = Window::open("YU-RIS other window", (320, 200)).unwrap();
        press_caption(&window);
        unsafe { SetCapture(other.handle) };
        assert!(window.events.drag.get().is_none());
        unsafe { ReleaseCapture() };

        // So do the focus leaving and a cancelled mode, for drag and press.
        for cancel in [WM_KILLFOCUS, WM_CANCELMODE] {
            for part in [HTCAPTION, HTCLOSE] {
                unsafe {
                    let at = frame_point(&window, part);
                    SendMessageW(window.handle, WM_NCLBUTTONDOWN, part as usize, at);
                    assert_eq!(GetCapture(), window.handle);
                }
                send(cancel);
                assert!(window.events.drag.get().is_none());
                assert!(window.events.pressed.get().is_none());
                assert!(unsafe { GetCapture() }.is_null());
            }
        }

        // A minimized window has no caption to drag it by.
        unsafe {
            ShowWindow(window.handle, SW_SHOWMINNOACTIVE);
            SendMessageW(window.handle, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        }
        assert!(window.events.drag.get().is_none());
    }

    #[test]
    fn minimize_hides_only_when_asked_and_toggle_restores() {
        use_hidden_desktop();
        let mut window = Window::open("YU-RIS window state test", (320, 200)).unwrap();
        window.show(true);
        for hide in [false, true] {
            window.minimize(true, hide);
            assert!(window.minimized());
            assert_eq!(window.visible(), !hide);
            window.minimize(false, false);
            assert!(!window.minimized());
            window.show(true);
        }
        for maximized in [true, false] {
            window.toggle_maximize().unwrap();
            assert!(messages());
            assert_eq!(window.maximized(), maximized);
        }
        // A maximized or full-screen window keeps its client size.
        window.toggle_maximize().unwrap();
        assert!(messages());
        let full = window.client_size().unwrap();
        window.resize_client((200, 100)).unwrap();
        assert_eq!(window.client_size().unwrap(), full);
        window.toggle_maximize().unwrap();
        assert!(messages());
        window.set_fullscreen(true).unwrap();
        let full = window.client_size().unwrap();
        window.resize_client((200, 100)).unwrap();
        assert_eq!(window.client_size().unwrap(), full);
    }

    #[test]
    fn the_client_answers_its_own_erase_and_follows_its_size() {
        let window = Window::open("YU-RIS client buffer test", (40, 20)).unwrap();
        let erased = unsafe { SendMessageW(window.handle, WM_ERASEBKGND, 0, 0) };
        assert_eq!(erased, 1);
        for size in [(40, 20), (160, 90), (80, 60)] {
            window.resize_client(size).unwrap();
            let wide = size.0.max(160) as i32;
            unsafe {
                let dc = GetDC(null_mut());
                let target = ClientBuffer::new(dc, (wide, 90)).unwrap();
                ReleaseDC(null_mut(), dc);
                SendMessageW(window.handle, WM_PRINTCLIENT, target.dc as usize, 0);
            }
            let buffer = window.events.client.borrow();
            let client = window.client_size().unwrap();
            assert_eq!(buffer.as_ref().unwrap().size, client);
        }
    }

    // A screen point the window reports as `part` of its frame.
    fn frame_point(window: &Window, part: u32) -> LPARAM {
        let rect = window.rect(false).unwrap();
        for y in rect.top..rect.bottom {
            for x in (rect.left..rect.right).rev() {
                let at = packed(x, y);
                if unsafe { SendMessageW(window.handle, WM_NCHITTEST, 0, at) } == part as isize {
                    return at;
                }
            }
        }
        panic!("no frame part {part}");
    }

    #[test]
    fn no_frame_message_enters_a_native_modal_loop() {
        let window = Window::open("YU-RIS frame loop test", (320, 200)).unwrap();
        window.events.modal_defaults.set(Some(0));
        let (x, y) = window.position().unwrap();
        let caption = packed(x + 100, y + 16);
        let buttons = [HTCLOSE, HTMINBUTTON, HTMAXBUTTON];
        let mut sent = vec![
            (WM_POPUPSYSTEMMENU, 0),
            (WM_CONTEXTMENU, window.handle as usize),
        ];
        for part in [HTCAPTION, HTSYSMENU].into_iter().chain(buttons) {
            for msg in [WM_NCRBUTTONDOWN, WM_NCRBUTTONUP, WM_NCRBUTTONDBLCLK] {
                sent.push((msg, part as usize));
            }
        }
        sent.push((WM_NCLBUTTONDOWN, HTSYSMENU as usize));
        for part in buttons {
            sent.push((WM_NCLBUTTONDOWN, part as usize));
            sent.push((WM_NCLBUTTONDBLCLK, part as usize));
        }
        // The low four bits of a system command belong to the system.
        for command in [SC_KEYMENU, SC_MOUSEMENU, SC_MOVE, SC_SIZE] {
            sent.extend([0, 1, 2, 8].map(|low| (WM_SYSCOMMAND, (command | low) as usize)));
        }
        sent.push((WM_SYSCHAR, 0x20));
        for (msg, wparam) in sent {
            unsafe {
                SendMessageW(window.handle, msg, wparam, caption);
                SendMessageW(window.handle, WM_LBUTTONUP, 0, packed(-5000, -5000));
            }
            let count = window.events.modal_defaults.replace(Some(0));
            assert_eq!(count, Some(0), "message {msg:#x}, part {wparam}");
        }
        assert!(messages());
        assert!(!window.take_close());
        assert!(!window.take_maximize());
        assert_eq!(window.take_minimize(), None);
    }

    #[test]
    fn caption_buttons_act_when_they_are_released_over_themselves() {
        use_hidden_desktop();
        let mut window = Window::open("YU-RIS caption button test", (420, 200)).unwrap();
        window.show(true);
        // Keep the window as it is and only latch the request.
        window.set_minimize_mode(false);
        window.set_maximize_mode(false);
        let click = |window: &Window, part, release: u32| {
            let press = frame_point(window, part);
            let mut up = message_point(frame_point(window, release));
            unsafe {
                SendMessageW(window.handle, WM_NCLBUTTONDOWN, part as usize, press);
                assert_eq!(GetCapture(), window.handle);
                SendMessageW(window.handle, WM_RBUTTONDOWN, 0, 0);
                SendMessageW(window.handle, WM_RBUTTONUP, 0, 0);
                assert_eq!(window.events.pressed.get(), Some(part));
                assert_ne!(ScreenToClient(window.handle, &mut up), 0);
                SendMessageW(window.handle, WM_LBUTTONUP, 0, packed(up.x, up.y));
            }
            assert!(messages());
            assert!(unsafe { GetCapture() }.is_null());
            assert_eq!(window.take_button(), None);
            (
                window.take_close(),
                window.take_minimize().is_some(),
                window.take_maximize(),
            )
        };
        assert_eq!(click(&window, HTCLOSE, HTCLOSE), (true, false, false));
        assert_eq!(
            click(&window, HTMINBUTTON, HTMINBUTTON),
            (false, true, false)
        );
        assert_eq!(
            click(&window, HTMAXBUTTON, HTMAXBUTTON),
            (false, false, true)
        );
        for part in [HTCLOSE, HTMINBUTTON, HTMAXBUTTON] {
            assert_eq!(click(&window, part, HTCAPTION), (false, false, false));
        }
        assert_eq!(click(&window, HTCLOSE, HTMINBUTTON), (false, false, false));

        // Another window taking the capture cancels the press.
        let other = Window::open("YU-RIS other window", (320, 200)).unwrap();
        let press = frame_point(&window, HTCLOSE);
        let mut up = message_point(press);
        unsafe {
            SendMessageW(window.handle, WM_NCLBUTTONDOWN, HTCLOSE as usize, press);
            SetCapture(other.handle);
            // System commands are dropped while a window holds the capture.
            ReleaseCapture();
            ScreenToClient(window.handle, &mut up);
            SendMessageW(window.handle, WM_LBUTTONUP, 0, packed(up.x, up.y));
        }
        assert!(messages());
        assert!(!window.take_close());

        // The maximize button of a maximized window restores it.
        window.set_maximize_mode(true);
        for maximized in [true, false] {
            let requested = click(&window, HTMAXBUTTON, HTMAXBUTTON).2;
            assert_eq!((requested, window.maximized()), (maximized, maximized));
        }

        window.set_maximize_button(false).unwrap();
        unsafe {
            let at = packed(0, 0);
            SendMessageW(window.handle, WM_NCLBUTTONDOWN, HTMAXBUTTON as usize, at);
        }
        assert!(window.events.pressed.get().is_none());
    }

    #[test]
    fn dragging_the_caption_of_a_maximized_window_restores_it_under_the_cursor() {
        use_hidden_desktop();
        let window = Window::open("YU-RIS maximized drag test", (420, 300)).unwrap();
        window.show(true);
        let size = |rect: RECT| (rect.right - rect.left, rect.bottom - rect.top);
        let normal = size(window.rect(false).unwrap());
        unsafe { ShowWindow(window.handle, SW_MAXIMIZE) };
        let full = window.rect(false).unwrap();
        let start = POINT {
            x: full.left + size(full).0 * 3 / 4,
            y: full.top + 16,
        };
        let move_to = |dx, dy| unsafe {
            let mut at = POINT {
                x: start.x + dx,
                y: start.y + dy,
            };
            assert_ne!(ScreenToClient(window.handle, &mut at), 0);
            drag_to(&window, at.x, at.y);
        };
        let press = || unsafe {
            let at = packed(start.x, start.y);
            SendMessageW(window.handle, WM_NCLBUTTONDOWN, HTCAPTION as usize, at);
        };

        // A press that stays in place is a click, not a drag.
        press();
        move_to(1, 0);
        assert!(window.maximized());
        unsafe { SendMessageW(window.handle, WM_LBUTTONUP, 0, 0) };
        assert!(window.maximized());

        press();
        move_to(60, 40);
        assert!(!window.maximized());
        let rect = window.rect(false).unwrap();
        assert_eq!(size(rect), normal);
        // The cursor keeps its place along the caption.
        let left = start.x + 60 - normal.0 * 3 / 4;
        assert!((rect.left - left).abs() <= 1, "{} {left}", rect.left);
        assert_eq!(rect.top, start.y + 40 - 16);
        move_to(70, 45);
        let next = window.rect(false).unwrap();
        assert_eq!((next.left, next.top), (rect.left + 10, rect.top + 5));
        assert_eq!(size(next), normal);

        // Escape gives up the drag and maximizes again.
        let key = |msg| unsafe {
            SendMessageW(window.handle, msg, usize::from(VK_ESCAPE), 0);
        };
        key(WM_KEYDOWN);
        assert!(unsafe { GetCapture() }.is_null());
        assert!(window.maximized());
        assert!(same_rect(&window.rect(false).unwrap(), &full));
        assert!(window.events.drag.get().is_none());
        assert_eq!(window.take_key(), None);
        // Outside a drag the script sees the key.
        key(WM_KEYDOWN);
        assert_eq!(window.take_key(), Some(VK_ESCAPE as u8));

        // A maximized window has no borders to drag.
        for part in [HTLEFT, HTTOP, HTBOTTOMRIGHT] {
            let at = packed(start.x, start.y);
            unsafe { SendMessageW(window.handle, WM_NCLBUTTONDOWN, part as usize, at) };
            assert!(window.events.drag.get().is_none());
        }
    }

    #[test]
    fn escape_returns_a_dragged_window_to_where_it_was() {
        let window = Window::open("YU-RIS escape drag test", (320, 200)).unwrap();
        let before = window.rect(false).unwrap();
        for part in [HTCAPTION, HTBOTTOMRIGHT] {
            let at = packed(before.left + 60, before.top + 16);
            unsafe { SendMessageW(window.handle, WM_NCLBUTTONDOWN, part as usize, at) };
            drag_to(&window, 120, 90);
            assert!(!same_rect(&window.rect(false).unwrap(), &before));
            unsafe { SendMessageW(window.handle, WM_KEYDOWN, VK_ESCAPE as usize, 0) };
            assert!(same_rect(&window.rect(false).unwrap(), &before));
            drag_to(&window, 160, 120);
            assert!(same_rect(&window.rect(false).unwrap(), &before));
        }

        // Left of and above the client the coordinates are negative.
        let mut at = POINT {
            x: before.left + 30,
            y: before.top + 6,
        };
        unsafe {
            let start = packed(at.x + 40, at.y + 12);
            SendMessageW(window.handle, WM_NCLBUTTONDOWN, HTCAPTION as usize, start);
            assert_ne!(ScreenToClient(window.handle, &mut at), 0);
        }
        assert!(at.y < 0);
        drag_to(&window, at.x - 60, at.y);
        let after = window.position().unwrap();
        assert_eq!(after, (before.left - 100, before.top - 12));
    }

    #[test]
    fn every_border_moves_only_its_own_edges() {
        // Left, top, right and bottom movement for a drag by (dx, dy).
        for (part, [left, top, right, bottom]) in [
            (HTLEFT, [1, 0, 0, 0]),
            (HTRIGHT, [0, 0, 1, 0]),
            (HTTOP, [0, 1, 0, 0]),
            (HTTOPLEFT, [1, 1, 0, 0]),
            (HTTOPRIGHT, [0, 1, 1, 0]),
            (HTBOTTOM, [0, 0, 0, 1]),
            (HTBOTTOMLEFT, [1, 0, 0, 1]),
            (HTBOTTOMRIGHT, [0, 0, 1, 1]),
        ] {
            for (dx, dy) in [(-14, -9), (17, 23)] {
                let window = Window::open("YU-RIS border drag test", (420, 300)).unwrap();
                let before = window.rect(false).unwrap();
                let start = POINT {
                    x: before.left + 50,
                    y: before.top + 50,
                };
                let mut at = POINT {
                    x: start.x + dx,
                    y: start.y + dy,
                };
                unsafe {
                    SendMessageW(
                        window.handle,
                        WM_NCLBUTTONDOWN,
                        part as usize,
                        packed(start.x, start.y),
                    );
                    assert_ne!(ScreenToClient(window.handle, &mut at), 0);
                }
                drag_to(&window, at.x, at.y);
                let after = window.rect(false).unwrap();
                let expected = RECT {
                    left: before.left + left * dx,
                    top: before.top + top * dy,
                    right: before.right + right * dx,
                    bottom: before.bottom + bottom * dy,
                };
                assert!(same_rect(&after, &expected), "part {part}, ({dx}, {dy})");
            }
        }
        // The opposite edge stays put when the minimum size is reached.
        let drag = |part, dx, dy| {
            let rect = RECT {
                left: 100,
                top: 100,
                right: 500,
                bottom: 400,
            };
            let drag = Drag {
                part,
                origin: POINT { x: 0, y: 0 },
                last: POINT { x: 0, y: 0 },
                rect,
                placed: rect,
                zoomed: false,
            };
            let rect = drag.rect(POINT { x: dx, y: dy }, 150, 60);
            [rect.left, rect.top, rect.right, rect.bottom]
        };
        assert_eq!(drag(HTTOPLEFT, 900, 900), [350, 340, 500, 400]);
        assert_eq!(drag(HTBOTTOMRIGHT, -900, -900), [100, 100, 250, 160]);
    }

    #[test]
    fn a_size_change_repaints_the_whole_client() {
        use_hidden_desktop();
        let window = Window::open("YU-RIS resize repaint test", (320, 200)).unwrap();
        window.show(true);
        window
            .present((2, 1), &[255, 0, 0, 255, 0, 0, 255, 255])
            .unwrap();
        // The picture is scaled to the client, so pixels that stay exposed
        // are stale as well.
        for (dx, dy) in [(200, 0), (-200, 0), (0, 120), (0, -120)] {
            assert!(messages());
            unsafe {
                let mut rect = RECT::default();
                assert_ne!(UpdateWindow(window.handle), 0);
                assert_eq!(GetUpdateRect(window.handle, null_mut(), 0), 0);
                ok(GetWindowRect(window.handle, &mut rect)).unwrap();
                ok(SetWindowPos(
                    window.handle,
                    null_mut(),
                    0,
                    0,
                    rect.right - rect.left + dx,
                    rect.bottom - rect.top + dy,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                ))
                .unwrap();
                let (mut update, mut client) = (RECT::default(), RECT::default());
                assert_ne!(GetUpdateRect(window.handle, &mut update, 0), 0);
                ok(GetClientRect(window.handle, &mut client)).unwrap();
                assert!(same_rect(&update, &client), "resize by {dx}, {dy}");
            }
        }
    }

    unsafe extern "system" fn count_drawing(
        _: HDC,
        _: *const HANDLETABLE,
        record: *const ENHMETARECORD,
        _: i32,
        seen: LPARAM,
    ) -> i32 {
        unsafe {
            (*(seen as *mut Vec<u32>)).push((*record).iType);
        }
        1
    }

    // A metafile DC records every drawing call it receives, whichever GDI
    // function made it.
    #[test]
    fn painting_reaches_the_client_dc_as_one_blit() {
        let window = Window::open("YU-RIS paint record test", (160, 100)).unwrap();
        let rgba = [60, 160, 224, 255].repeat(80 * 40);
        window.present((80, 40), &rgba).unwrap();
        let recorded = |messages: &[u32]| unsafe {
            let dc = CreateEnhMetaFileW(null_mut(), null(), null(), null());
            assert!(!dc.is_null());
            for &message in messages {
                SendMessageW(window.handle, message, dc as usize, 0);
            }
            let file = CloseEnhMetaFile(dc);
            let mut seen: Vec<u32> = Vec::new();
            let list = &raw mut seen as LPARAM;
            EnumEnhMetaFile(null_mut(), file, Some(count_drawing), list as _, null());
            DeleteEnhMetaFile(file);
            assert_eq!((seen.first(), seen.last()), (Some(&1), Some(&14)));
            seen[1..seen.len() - 1].to_vec()
        };
        // A metafile starts with EMR_HEADER (1) and ends with EMR_EOF (14).
        const EMR_BITBLT: u32 = 76;
        assert_eq!(recorded(&[WM_ERASEBKGND]), []);
        assert_eq!(recorded(&[WM_PRINTCLIENT]), [EMR_BITBLT]);
        assert_eq!(
            recorded(&[WM_PRINTCLIENT, WM_ERASEBKGND, WM_PRINTCLIENT]),
            [EMR_BITBLT; 2]
        );
    }

    #[test]
    fn real_wm_paint_presents_static_frames_without_filling_the_window_dc() {
        use_hidden_desktop();
        let window = Window::open("YU-RIS paint regression", (160, 100)).unwrap();
        unsafe {
            ShowWindow(window.handle, SW_SHOWNOACTIVATE);
        }
        let rgba = [60, 160, 224, 255].repeat(80 * 40);
        window.present((80, 40), &rgba).unwrap();
        let before = window.events.client_blits.get();
        let paints = window.events.client_paints.get();
        let erases = window.events.erase_requests.get();
        WINDOW_FILLS.with(|fills| fills.set((window.handle, 0)));

        for _ in 0..120 {
            // BeginPaint will dispatch WM_ERASEBKGND for this update region.
            assert_ne!(unsafe { InvalidateRect(window.handle, null(), 1) }, 0);
            window.present((80, 40), &rgba).unwrap();
        }

        let window_fills = WINDOW_FILLS.with(|fills| fills.replace((null_mut(), 0)).1);
        let after = window.events.client_blits.get();
        assert_eq!(window.events.client_paints.get() - paints, 120);
        assert_eq!(window.events.erase_requests.get() - erases, 120);
        assert_eq!((after.0 - before.0, after.1 - before.1), (120, 0));
        assert_eq!(window_fills, 0, "FillRect calls to the client window DC");
        eprintln!("120 WM_PAINT and WM_ERASEBKGND pairs, 120 frame blits, 0 DC fills");
    }

    #[test]
    fn hidden_hwnd_reads_its_client_size_and_latches_close() {
        let window = Window::open("YU-RIS native window test", (180, 100)).unwrap();
        assert!(!window.visible());
        assert_eq!(window.client_size().unwrap(), (180, 100));
        window.resize_client((320, 200)).unwrap();
        assert_eq!(window.client_size().unwrap(), (320, 200));
        // Send to our hidden fixture HWND, which stays alive until Window drops.
        unsafe {
            SendMessageW(window.handle, WM_CLOSE, 0, 0);
        }
        assert!(window.take_close());
        assert!(!window.take_close());
        assert_eq!(window.client_size().unwrap(), (320, 200));
    }

    #[test]
    fn window_modes_latch_requests_and_control_the_native_button_action() {
        let window = Window::open("YU-RIS window mode test", (320, 200)).unwrap();
        let send = |command| unsafe {
            SendMessageW(window.handle, WM_SYSCOMMAND, command as usize, 0);
        };
        window.events.modal_defaults.set(Some(0));
        window.set_minimize_mode(false);
        window.set_maximize_mode(false);

        send(SC_MINIMIZE);
        window.set_minimize_mode(true);
        assert_eq!(window.take_minimize(), Some(true));
        window.toggle_maximize().unwrap();
        assert!(messages());
        assert!(window.take_maximize());
        assert_eq!(window.events.modal_defaults.get(), Some(0));

        window.set_maximize_mode(true);
        send(SC_MINIMIZE);
        send(SC_MAXIMIZE);
        window.set_minimize_mode(false);
        assert_eq!(window.take_minimize(), Some(false));
        assert!(window.take_maximize());
        assert_eq!(window.events.modal_defaults.get(), Some(2));
    }

    #[test]
    fn system_keys_and_caption_drag_return_to_the_message_pump() {
        let window = Window::open("YU-RIS nonmodal window test", (320, 200)).unwrap();
        window.events.modal_defaults.set(Some(0));
        let send = |msg, wparam, lparam| unsafe {
            SendMessageW(window.handle, msg, wparam, lparam);
        };
        send(WM_SYSKEYDOWN, 0x12, 0); // Alt stays visible to the VM.
        assert_eq!(window.take_key(), Some(0x12));
        send(WM_SYSKEYUP, 0x12, 0);
        send(WM_KEYDOWN, usize::from(VK_F10), 0); // F10 also arrives as an ordinary key.
        assert_eq!(window.take_key(), Some(0x79));
        send(WM_KEYUP, usize::from(VK_F10), 0);
        send(WM_SYSCOMMAND, SC_KEYMENU as usize, 0);
        send(WM_SYSCOMMAND, SC_MOVE as usize, 0);
        send(WM_SYSCOMMAND, SC_SIZE as usize, 0);

        let (x, y) = window.position().unwrap();
        let start = POINT {
            x: x + 100,
            y: y + 16,
        };
        send(
            WM_NCLBUTTONDOWN,
            HTCAPTION as usize,
            packed(start.x, start.y),
        );
        assert_eq!(window.events.modal_defaults.get(), Some(0));

        let mut next = POINT {
            x: start.x + 30,
            y: start.y + 21,
        };
        assert_ne!(unsafe { ScreenToClient(window.handle, &mut next) }, 0);
        send(WM_MOUSEMOVE, 1, packed(next.x, next.y));
        assert_eq!(window.position().unwrap(), (x + 30, y + 21));
        send(WM_LBUTTONUP, 0, packed(next.x, next.y));
        send(WM_MOUSEMOVE, 0, packed(next.x + 10, next.y + 5));
        assert_eq!(window.position().unwrap(), (x + 30, y + 21));
        assert_eq!(window.take_button(), None);

        let (x, y) = window.position().unwrap();
        let (w, h) = window.client_size().unwrap();
        let edge = window.rect(false).unwrap();
        send(
            WM_NCLBUTTONDOWN,
            HTBOTTOMRIGHT as usize,
            packed(edge.right - 1, edge.bottom - 1),
        );
        let mut next = POINT {
            x: edge.right + 29,
            y: edge.bottom + 19,
        };
        assert_ne!(unsafe { ScreenToClient(window.handle, &mut next) }, 0);
        send(WM_MOUSEMOVE, 1, packed(next.x, next.y));
        send(WM_LBUTTONUP, 0, packed(next.x, next.y));
        assert_eq!(window.client_size().unwrap(), (w + 30, h + 20));
        assert_eq!(window.position().unwrap(), (x, y));

        // Without the Alt bit the window that has the focus is another one.
        send(WM_SYSKEYDOWN, usize::from(VK_F4), 0);
        assert!(!window.take_close());
        send(WM_SYSKEYDOWN, usize::from(VK_F4), 1 << 29);
        assert!(window.take_close());
    }

    #[test]
    fn print_client_retains_pixels_when_composition_is_busy() {
        let window = Window::open("YU-RIS client presentation test", (320, 200)).unwrap();
        let target = unsafe {
            let dc = GetDC(window.handle);
            assert!(!dc.is_null());
            let target = ClientBuffer::new(dc, (320, 200));
            ReleaseDC(window.handle, dc);
            target.unwrap()
        };
        let paint = || unsafe {
            SendMessageW(
                window.handle,
                WM_PRINTCLIENT,
                target.dc as usize,
                PRF_CLIENT as isize,
            );
        };
        let rgba = [60, 160, 224, 255].repeat(100 * 50);
        window.present((100, 50), &rgba).unwrap();
        paint();
        let after = window.events.client_blits.get();
        assert_eq!(after.1, 0);
        assert_eq!(unsafe { GetPixel(target.dc, 160, 100) }, 0x00e0_a03c);
        assert_eq!(unsafe { GetPixel(target.dc, 160, 0) }, 0);

        let busy = window.events.image.borrow_mut();
        paint();
        assert_eq!(window.events.client_blits.get(), after);
        assert_eq!(unsafe { GetPixel(target.dc, 160, 100) }, 0x00e0_a03c);
        drop(busy);
        paint();
        assert_eq!(window.events.client_blits.get(), (after.0 + 1, after.1));

        // A new frame replaces the composed one, and an unchanged client is
        // composed once.
        let rgba = [10, 20, 30, 255].repeat(100 * 50);
        window.present((100, 50), &rgba).unwrap();
        paint();
        assert_eq!(unsafe { GetPixel(target.dc, 160, 100) }, 0x001e_140a);
    }
}
