use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
#[cfg(not(test))]
use windows_sys::Win32::Media::Multimedia::joyGetNumDevs;
use windows_sys::Win32::Media::Multimedia::{JOYINFOEX, joyGetPosEx};
use windows_sys::Win32::Media::timeGetTime;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyboardState, ReleaseCapture, SetCapture, SetFocus, VK_F10, VK_MENU,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::BOOL;
use windows_sys::w;

use super::Viewport;
mod movie;
pub use movie::MovieWindow;

#[cfg(test)]
use tests::tracked_create_window as CreateWindowExW;
#[cfg(test)]
use tests::tracked_fill_rect as FillRect;
#[cfg(test)]
use tests::tracked_flash_window_ex as FlashWindowEx;
#[cfg(test)]
use tests::tracked_joy_get_num_devs as joyGetNumDevs;
#[cfg(test)]
use tests::tracked_send_message as SendMessageW;
#[cfg(test)]
use tests::tracked_track_popup as TrackPopupMenu;

const EM_LIMITTEXT: u32 = 0xc5;
#[cfg(any(test, feature = "testing"))]
const EM_SETSEL: u32 = 0xb1;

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

struct InputDialog {
    caption: Vec<u16>,
    prompt: Vec<u16>,
    default_text: Vec<u16>,
    limit: i32,
    text: Option<String>,
}

pub struct DragMask {
    size: (u32, u32),
    origin: (i32, i32),
    pixels: Vec<bool>,
}

/// One materialized ANSI menu entry. An empty name denotes a separator.
pub struct MenuItem {
    pub name: Vec<u8>,
    pub enabled: bool,
    pub checked: bool,
    pub code: u32,
    pub children: Option<Vec<MenuItem>>,
}

/// The menu bank is shared by a game's windows. Replacing it destroys the
/// previous menu even when a different HWND still holds that old handle.
#[derive(Default)]
pub struct MenuBank {
    root: HMENU,
}

impl Drop for MenuBank {
    fn drop(&mut self) {
        self.clear();
    }
}

impl MenuBank {
    /// Rebuilds the separate popup bank, including its dummy MENUSET root.
    pub fn prepare_popup(&mut self, items: Vec<MenuItem>) -> io::Result<()> {
        self.clear();
        self.root = unsafe { CreateMenu() };
        if self.root.is_null() {
            return Err(io::Error::last_os_error());
        }
        Self::fill(
            self.root,
            &[MenuItem {
                name: b"MENUSET".to_vec(),
                enabled: true,
                checked: false,
                code: 1,
                children: Some(items),
            }],
        )
    }

    /// Returns the full command, including zero when the popup is cancelled.
    pub fn track_popup(&self, window: &Window, point: (i32, i32)) -> u32 {
        #[cfg(any(test, feature = "testing"))]
        testing::assert_hidden_desktop();
        #[cfg(any(test, feature = "testing"))]
        if let Some(command) = window.events.popup_result.get() {
            window
                .events
                .popup_calls
                .borrow_mut()
                .push(testing::PopupCall {
                    point,
                    command,
                    presented_size: window
                        .events
                        .image
                        .borrow()
                        .as_ref()
                        .map(|image| image.size),
                });
            if window.events.popup_close.replace(false) {
                testing::close_owned_window(window.handle);
            }
            return command;
        }
        unsafe {
            TrackPopupMenu(
                GetSubMenu(self.root, 0),
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.0,
                point.1,
                0,
                window.handle,
                null(),
            ) as u32
        }
    }

    fn clear(&mut self) {
        if !self.root.is_null() {
            unsafe { DestroyMenu(self.root) };
            self.root = null_mut();
        }
    }

    fn fill(handle: HMENU, items: &[MenuItem]) -> io::Result<()> {
        for (index, item) in items.iter().enumerate() {
            let child = if item.children.is_some() {
                let child = unsafe { CreateMenu() };
                if child.is_null() {
                    return Err(io::Error::last_os_error());
                }
                child
            } else {
                null_mut()
            };
            let mut name = item.name.clone();
            name.push(0);
            let info = MENUITEMINFOA {
                cbSize: std::mem::size_of::<MENUITEMINFOA>() as u32,
                fMask: MIIM_FTYPE
                    | MIIM_STATE
                    | MIIM_ID
                    | if child.is_null() { 0 } else { MIIM_SUBMENU }
                    | if item.name.is_empty() { 0 } else { MIIM_STRING },
                fType: if item.name.is_empty() {
                    MFT_SEPARATOR
                } else {
                    MFT_STRING
                },
                fState: if item.enabled {
                    MFS_ENABLED
                } else {
                    MFS_DISABLED
                } | if item.checked {
                    MFS_CHECKED
                } else {
                    MFS_UNCHECKED
                },
                wID: item.code,
                hSubMenu: child,
                dwTypeData: name.as_mut_ptr(),
                cch: (name.len() - 1) as u32,
                ..Default::default()
            };
            if unsafe { InsertMenuItemA(handle, index as u32, 1, &info) } == 0 {
                let error = io::Error::last_os_error();
                if !child.is_null() {
                    unsafe { DestroyMenu(child) };
                }
                return Err(error);
            }
            if let Some(children) = &item.children {
                Self::fill(child, children)?;
            }
        }
        Ok(())
    }

    /// A partial native rebuild replaces the bank but leaves the previous
    /// HWND attachment alone. An empty association detaches this HWND.
    pub fn bind(
        &mut self,
        window: &Window,
        items: Option<&[MenuItem]>,
        complete: bool,
    ) -> io::Result<()> {
        self.clear();
        let Some(items) = items else {
            return window.clear_menu();
        };
        self.root = unsafe { CreateMenu() };
        if self.root.is_null() {
            return Err(io::Error::last_os_error());
        }
        Self::fill(self.root, items)?;
        if complete {
            unsafe {
                ok(SetMenu(window.handle, self.root))?;
                ok(DrawMenuBar(window.handle))?;
            }
        }
        Ok(())
    }
}

impl DragMask {
    pub fn new(size: (u32, u32), origin: (i32, i32), rgba: &[u8]) -> io::Result<Self> {
        if size.0 > i32::MAX as u32
            || size.1 > i32::MAX as u32
            || u64::from(size.0) * u64::from(size.1) * 4 != rgba.len() as u64
        {
            return Err(io::Error::other("invalid window drag bitmap"));
        }
        Ok(Self {
            size,
            origin,
            pixels: rgba
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| pixel[..3] != [0, 0, 0])
                .collect(),
        })
    }

    fn contains(&self, (x, y): (i32, i32)) -> bool {
        if x < 0 || y < 0 || x as u32 >= self.size.0 || y as u32 >= self.size.1 {
            return false;
        }
        let (x, y) = (x.wrapping_sub(self.origin.0), y.wrapping_sub(self.origin.1));
        if x < 0 || y < 0 || x as u32 >= self.size.0 || y as u32 >= self.size.1 {
            return false;
        }
        self.pixels[y as usize * self.size.0 as usize + x as usize]
    }
}

fn input_template(version: u32) -> Vec<u32> {
    fn dwords(words: &mut Vec<u16>, values: &[u32]) {
        for &value in values {
            words.extend([value as u16, (value >> 16) as u16]);
        }
    }
    let mut words = vec![1, 0xffff];
    dwords(&mut words, &[0, 0, 0x80c8_08c0]);
    let legacy = version == 290;
    words.extend([
        3,
        0,
        0,
        if legacy { 162 } else { 155 },
        84,
        0,
        0,
        0,
        10,
        0,
        0x0100,
    ]);
    words.extend("\u{ff2d}\u{ff33} \u{ff30}\u{30b4}\u{30b7}\u{30c3}\u{30af}".encode_utf16());
    words.push(0);
    // IDD_YSI: the default OK button, an ANSI single-line edit, and its prompt.
    for (extended, style, rect, id, class, text) in [
        (
            0,
            0x5001_0f01,
            [if legacy { 56 } else { 51 }, 63, 50, 14],
            1,
            0x80,
            "OK",
        ),
        (
            0x0002_0000,
            0x5001_0080,
            [7, 41, if legacy { 148 } else { 141 }, 14],
            1000,
            0x81,
            "",
        ),
        (
            0,
            0x5002_0201,
            [7, 7, if legacy { 148 } else { 141 }, 24],
            1001,
            0x82,
            "",
        ),
    ] {
        if !words.len().is_multiple_of(2) {
            words.push(0);
        }
        dwords(&mut words, &[0, extended, style]);
        words.extend(rect);
        dwords(&mut words, &[id]);
        words.extend([0xffff, class]);
        words.extend(text.encode_utf16());
        words.extend([0, 0]);
    }
    if !words.len().is_multiple_of(2) {
        words.push(0);
    }
    words
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[lo, hi]| u32::from(lo) | u32::from(hi) << 16)
        .collect()
}

unsafe extern "system" fn input_dialog_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, lparam);
            let state = &mut *(lparam as *mut InputDialog);
            EnableMenuItem(GetSystemMenu(hwnd, 0), SC_CLOSE, MF_DISABLED | MF_GRAYED);
            SetWindowTextW(hwnd, state.caption.as_ptr());
            SetDlgItemTextW(hwnd, 1000, state.default_text.as_ptr());
            SetDlgItemTextW(hwnd, 1001, state.prompt.as_ptr());
            let edit = GetDlgItem(hwnd, 1000);
            if state.limit > 0 {
                SendMessageW(edit, EM_LIMITTEXT, state.limit as usize, 0);
            }
            SetFocus(edit);
            #[cfg(any(test, feature = "testing"))]
            testing::input_ready(hwnd, edit);
        } else if msg == WM_COMMAND && wparam as u16 == 1 {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut InputDialog;
            if let Some(state) = ptr.as_mut() {
                let mut text = vec![0; 0x1000];
                let length =
                    GetWindowTextW(GetDlgItem(hwnd, 1000), text.as_mut_ptr(), text.len() as i32);
                state.text = Some(String::from_utf16_lossy(&text[..length as usize]));
                EndDialog(hwnd, 1);
            }
        }
        0
    }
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

/// Sent by the shell to open the system menu. The SDK does not name it.
#[cfg(any(test, feature = "testing"))]
const WM_POPUPSYSTEMMENU: u32 = 0x313;

#[derive(Default)]
struct Events {
    sound_active: Arc<AtomicBool>,
    sound_pause: Arc<AtomicBool>,
    caption_sound_pause: AtomicBool,
    close: Cell<bool>,
    close_mode: Cell<Option<u8>>,
    close_requested: Cell<bool>,
    exit_requested: Cell<bool>,
    destroyed: Cell<bool>,
    script_minimize: Cell<bool>,
    script_maximize: Cell<bool>,
    minimize_requested: Cell<Option<bool>>,
    maximize_requested: Cell<bool>,
    wheel: Cell<i16>,
    moved: Cell<bool>,
    key_pressed: Cell<Option<u8>>,
    mouse_pressed: Cell<Option<u8>>,
    menu_command: RefCell<Option<Rc<Cell<i64>>>>,
    size_reset_command: Cell<bool>,
    size_reset_menu: Cell<bool>,
    menu_offset: Cell<(i32, i32)>,
    scale_mode: Cell<Option<u8>>,
    #[cfg(any(test, feature = "testing"))]
    popup_pointer: Cell<Option<(i32, i32)>>,
    #[cfg(any(test, feature = "testing"))]
    popup_result: Cell<Option<u32>>,
    #[cfg(any(test, feature = "testing"))]
    popup_close: Cell<bool>,
    #[cfg(any(test, feature = "testing"))]
    popup_calls: RefCell<Vec<testing::PopupCall>>,
    buttons: Cell<u8>,
    /// The last screen position read or set.
    mouse: Cell<POINT>,
    cursor: Cell<HCURSOR>,
    custom_cursor: Cell<HCURSOR>,
    resize_canvas: Cell<Option<(u32, u32)>>,
    movie_lock: Cell<bool>,
    movie_client: Cell<Option<(i32, i32)>>,
    drag_mask: RefCell<Option<Rc<DragMask>>>,
    logical_cursor: Cell<(i32, i32)>,
    client_drag: Cell<Option<LPARAM>>,
    caption_started: Cell<Option<u32>>,
    caption_pause: Cell<u32>,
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
    #[cfg(any(test, feature = "testing"))]
    modal_defaults: Cell<Option<u32>>,
    #[cfg(any(test, feature = "testing"))]
    active_override: Cell<Option<bool>>,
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
        #[cfg(any(test, feature = "testing"))]
        testing::assert_hidden_desktop();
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
            let style = (WS_OVERLAPPEDWINDOW & !WS_THICKFRAME) | WS_CLIPCHILDREN;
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
        #[cfg(any(test, feature = "testing"))]
        if let Some(active) = self.events.active_override.get() {
            return active;
        }
        unsafe { GetForegroundWindow() == self.handle }
    }

    pub(crate) fn handle(&self) -> HWND {
        self.handle
    }

    /// Updated by the window procedure, including inside native modal loops.
    /// It stays valid after HWND destruction and contains no window pointers.
    pub fn sound_activity(&self) -> Arc<AtomicBool> {
        self.events.sound_active.clone()
    }

    /// Routes commands from this window to a slot shared by its game windows.
    /// `size_reset` also routes system command 30001, which only some
    /// versions' window procedures answer.
    pub fn route_menu_commands(&self, slot: Rc<Cell<i64>>, size_reset: bool) {
        *self.events.menu_command.borrow_mut() = Some(slot);
        self.events.size_reset_command.set(size_reset);
    }

    /// Adds the main window's ANSI size-reset item once. Win32 owns this menu.
    /// The original creation path ignores insertion and redraw failures.
    pub fn enable_size_reset_menu(&self) {
        if self.events.size_reset_menu.replace(true) {
            return;
        }
        // The original passes this CP932 label to InsertMenuItemA.
        let mut name = b"\x83\x45\x83\x42\x83\x93\x83\x68\x83\x45\x83\x54\x83\x43\x83\x59\x8f\x89\x8a\xfa\x89\xbb\0".to_vec();
        let mut item = MENUITEMINFOA {
            cbSize: std::mem::size_of::<MENUITEMINFOA>() as u32,
            fMask: MIIM_TYPE,
            fType: MFT_SEPARATOR,
            ..Default::default()
        };
        unsafe {
            InsertMenuItemA(GetSystemMenu(self.handle, 0), 0, 1, &item);
            item.fMask = MIIM_TYPE | MIIM_ID | MIIM_DATA;
            item.fType = MFT_STRING;
            item.wID = 30001;
            item.dwTypeData = name.as_mut_ptr();
            InsertMenuItemA(GetSystemMenu(self.handle, 0), 0, 1, &item);
            DrawMenuBar(self.handle);
        }
    }

    pub fn sound_pause(&self) -> Arc<AtomicBool> {
        self.events.sound_pause.clone()
    }
    pub fn caption_sound_pause(&self, enabled: bool) {
        self.events
            .caption_sound_pause
            .store(enabled, Ordering::Relaxed);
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

    pub fn set_alpha(&self, alpha: i32) -> io::Result<()> {
        unsafe {
            let style = GetWindowLongW(self.handle, GWL_EXSTYLE) as u32;
            SetWindowLongW(self.handle, GWL_EXSTYLE, (style | WS_EX_LAYERED) as i32);
            ok(SetLayeredWindowAttributes(
                self.handle,
                0,
                alpha.min(255) as u8,
                LWA_ALPHA,
            ))
        }
    }

    pub fn set_region_image(&self, size: (u32, u32), rgba: &[u8]) -> io::Result<()> {
        let data = region_data(size, rgba)?;
        unsafe {
            let region = ExtCreateRegion(null(), (data.len() * 4) as u32, data.as_ptr().cast());
            if region.is_null() {
                return Err(io::Error::last_os_error());
            }
            if SetWindowRgn(self.handle, region, 1) == 0 {
                let error = io::Error::last_os_error();
                DeleteObject(region);
                return Err(error);
            }
        }
        Ok(())
    }

    pub fn clear_menu(&self) -> io::Result<()> {
        unsafe {
            ok(SetMenu(self.handle, null_mut()))?;
            ok(DrawMenuBar(self.handle))
        }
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

    pub fn set_resize_canvas(&self, canvas: Option<(u32, u32)>) {
        self.events.resize_canvas.set(canvas);
    }
    pub fn set_movie_resize_lock(&self, locked: bool) {
        // A minimized window has no client size. Restoring it supplies one.
        if self.events.movie_lock.replace(locked) != locked {
            self.events.movie_client.set(
                self.client_size()
                    .ok()
                    .filter(|_| locked && !self.minimized()),
            );
        }
    }

    pub fn set_drag_mask(&self, mask: Option<Rc<DragMask>>) {
        *self.events.drag_mask.borrow_mut() = mask;
    }

    pub fn set_logical_cursor(&self, point: (i64, i64)) {
        self.events
            .logical_cursor
            .set((point.0 as i32, point.1 as i32));
    }

    pub fn start_client_drag(&self) {
        if let Some(at) = self.events.client_drag.take() {
            unsafe {
                PostMessageW(self.handle, WM_NCLBUTTONDOWN, HTCAPTION as usize, at);
            }
        }
    }

    /// A press that no release followed ends here. With BACKGROUNDEXEC the
    /// engine forgets it (481 0x45bc60, 555 0x45c5fc).
    pub fn take_caption_pause_ms(&self, background: bool) -> u32 {
        if background {
            self.events.caption_started.set(None);
            self.events.sound_pause.store(false, Ordering::Relaxed);
        } else {
            finish_caption(&self.events, unsafe { timeGetTime() });
        }
        self.events.caption_pause.replace(0)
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

    /// Applies the decoded yscfg scale mode to fullscreen scene presentation.
    pub fn set_scale_mode(&self, mode: u8) {
        if mode <= 3 && self.events.scale_mode.replace(Some(mode)) != Some(mode) {
            self.events.client_dirty.set(true);
        }
    }

    /// Uses the same rectangle as the cached Win32 paint handler.
    pub fn viewport(&self, logical: (u32, u32)) -> io::Result<Option<Viewport>> {
        let client = self.client_size()?;
        Ok(unsafe { image_viewport(self.handle, &self.events, logical, client) })
    }

    pub fn set_fullscreen(&mut self, enabled: bool) -> io::Result<()> {
        if self.fullscreen() == enabled {
            return Ok(());
        }
        let (rect, style) = if enabled {
            let monitor = self.monitor()?.monitorInfo.rcMonitor;
            self.fullscreen = Some(self.rect(false)?);
            (monitor, WS_POPUP | WS_CLIPCHILDREN)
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

    pub fn close_pending(&self) -> bool {
        self.events.close.get()
    }

    /// Enables the verified 555 game-window close routing.
    pub fn set_close_mode(&self, mode: u8) {
        self.events.close_mode.set(Some(mode));
    }

    pub fn take_close_request(&self) -> bool {
        self.events.close_requested.replace(false)
    }

    pub fn destroyed(&self) -> bool {
        self.events.destroyed.get()
    }

    pub fn exit_requested(&self) -> bool {
        self.events.exit_requested.get()
    }

    pub fn destroy(&self) {
        if !self.destroyed() {
            unsafe { DestroyWindow(self.handle) };
        }
    }

    pub fn take_wheel(&self) -> i16 {
        self.events.wheel.replace(0)
    }

    pub fn take_move(&self) -> bool {
        self.events.moved.replace(false)
    }

    pub fn take_key(&self) -> Option<u8> {
        self.events.key_pressed.take()
    }

    pub fn take_button(&self) -> Option<u8> {
        self.events.mouse_pressed.take()
    }

    /// MENUACT subtracts the last presenter offset from the screen pointer.
    pub fn popup_point(&self) -> io::Result<(i32, i32)> {
        #[cfg(any(test, feature = "testing"))]
        let injected = self.events.popup_pointer.get();
        #[cfg(not(any(test, feature = "testing")))]
        let injected: Option<(i32, i32)> = None;
        let mut point = POINT::default();
        if let Some((x, y)) = injected {
            point = POINT { x, y };
        } else {
            unsafe { ok(GetCursorPos(&mut point))? };
        }
        let offset = self.events.menu_offset.get();
        Ok((
            point.x.wrapping_sub(offset.0),
            point.y.wrapping_sub(offset.1),
        ))
    }

    pub fn post_menu_command(&self, command: u32) -> io::Result<()> {
        unsafe { ok(PostMessageW(self.handle, WM_COMMAND, command as usize, 0)) }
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
        let shape = *SHAPES.get(index).unwrap_or(&IDC_ARROW);
        let handle = unsafe { LoadCursorW(null_mut(), shape) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        self.events.cursor.set(handle);
        self.update_cursor();
        Ok(())
    }

    pub fn set_cursor_image(
        &self,
        size: (u32, u32),
        hotspot: (u16, u16),
        rgba: &[u8],
    ) -> io::Result<()> {
        if size.0 == 0
            || size.1 == 0
            || size.0 > i32::MAX as u32
            || size.1 > i32::MAX as u32
            || u64::from(size.0) * u64::from(size.1) * 4 != rgba.len() as u64
        {
            return Err(io::Error::other("invalid custom cursor bitmap"));
        }
        unsafe {
            let dc = GetDC(self.handle);
            if dc.is_null() {
                return Err(io::Error::last_os_error());
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size.0 as i32,
                    biHeight: -(size.1 as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..BITMAPINFOHEADER::default()
                },
                ..BITMAPINFO::default()
            };
            let mut bits = null_mut();
            let color = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let mask = CreateBitmap(size.0 as i32, size.1 as i32, 1, 1, null());
            let mut handle = null_mut();
            if !color.is_null() && !bits.is_null() && !mask.is_null() {
                let bytes = std::slice::from_raw_parts_mut(bits.cast::<u8>(), rgba.len());
                for (out, &[r, g, b, a]) in bytes
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(rgba.as_chunks::<4>().0)
                {
                    *out = [b, g, r, a];
                }
                handle = CreateIconIndirect(&ICONINFO {
                    fIcon: 0,
                    xHotspot: u32::from(hotspot.0),
                    yHotspot: u32::from(hotspot.1),
                    hbmMask: mask,
                    hbmColor: color,
                });
            }
            let error = io::Error::last_os_error();
            if !mask.is_null() {
                DeleteObject(mask);
            }
            if !color.is_null() {
                DeleteObject(color);
            }
            ReleaseDC(self.handle, dc);
            if handle.is_null() {
                return Err(error);
            }
            self.events.cursor.set(handle);
            let old = self.events.custom_cursor.replace(handle);
            if !old.is_null() {
                if GetCursor() == old {
                    SetCursor(handle);
                }
                DestroyCursor(old);
            }
            self.update_cursor();
        }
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
            dwFlags: FLASHW_TRAY,
            uCount: count,
            dwTimeout: interval,
        };
        unsafe {
            FlashWindowEx(&info);
        }
    }

    pub fn dialog(&self, text: &str, caption: &str, buttons: u32) -> i32 {
        #[cfg(any(test, feature = "testing"))]
        testing::assert_hidden_desktop();
        #[cfg(any(test, feature = "testing"))]
        assert!(
            !testing::expects_input(),
            "expected an input dialog, received a confirmation"
        );
        #[cfg(any(test, feature = "testing"))]
        testing::record_dialog(text, caption, buttons);
        #[cfg(any(test, feature = "testing"))]
        if let Some(answer) = testing::answer_dialog() {
            return answer;
        }
        let text = wide(text);
        let caption = wide(caption);
        // The API reads both NUL-terminated buffers for this synchronous call.
        unsafe { MessageBoxW(self.handle, text.as_ptr(), caption.as_ptr(), buttons) }
    }

    pub fn input_dialog(
        &self,
        version: u32,
        prompt: &str,
        caption: &str,
        default: &str,
        limit: i32,
    ) -> io::Result<Option<String>> {
        #[cfg(any(test, feature = "testing"))]
        testing::assert_hidden_desktop();
        #[cfg(any(test, feature = "testing"))]
        if let Some(answer) = testing::answer_dialog() {
            assert_eq!(answer, 0, "input dialog fixture declares cancellation");
            return Ok(None);
        }
        let terminated = |text: &str| text.encode_utf16().chain([0]).collect();
        let mut state = InputDialog {
            caption: terminated(caption),
            prompt: terminated(prompt),
            default_text: terminated(default),
            limit,
            text: None,
        };
        let template = input_template(version);
        let result = unsafe {
            DialogBoxIndirectParamW(
                GetModuleHandleW(null()),
                template.as_ptr().cast(),
                self.handle,
                Some(input_dialog_proc),
                (&raw mut state) as isize,
            )
        };
        if result == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(state.text)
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
            image.bgra.resize(rgba.len(), 0);
            let pixels = image.bgra.as_chunks_mut::<4>().0;
            for (pixel, &[r, g, b, _]) in pixels.iter_mut().zip(rgba.as_chunks::<4>().0) {
                *pixel = [b, g, r, 0];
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
        // Releasing a host is not a request to quit this thread's next game.
        self.events.close_mode.set(None);
        self.destroy();
        unsafe {
            let custom = self.events.custom_cursor.get();
            if !custom.is_null() {
                DestroyCursor(custom);
            }
        }
    }
}

pub fn messages() -> bool {
    dispatch(PM_REMOVE)
}

/// Leaves keyboard and mouse messages in the queue, in their order and with
/// their key state.
pub fn messages_but_input() -> bool {
    dispatch(PM_REMOVE | PM_QS_PAINT | PM_QS_POSTMESSAGE | PM_QS_SENDMESSAGE)
}

fn dispatch(which: PEEK_MESSAGE_REMOVE_TYPE) -> bool {
    let mut msg = MSG::default();
    // The window owner drains this thread's message queue.
    unsafe {
        while PeekMessageW(&mut msg, null_mut(), 0, 0, which) != 0 {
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

pub struct Gamepads {
    states: Vec<JOYINFOEX>,
}

impl Default for Gamepads {
    fn default() -> Self {
        Self::new()
    }
}

impl Gamepads {
    pub fn new() -> Self {
        let count = unsafe { joyGetNumDevs() }.min(16);
        Self {
            states: (0..count)
                .map(|_| JOYINFOEX {
                    dwSize: std::mem::size_of::<JOYINFOEX>() as u32,
                    dwFlags: 0x83,
                    ..JOYINFOEX::default()
                })
                .collect(),
        }
    }

    pub fn poll(&mut self) -> [bool; 16 * 36] {
        #[cfg(any(test, feature = "testing"))]
        if testing::gamepads_are_fixed() {
            return self.poll_with(|_, _| 0);
        }
        self.poll_with(|id, state| unsafe { joyGetPosEx(id, state) })
    }

    fn poll_with(&mut self, mut read: impl FnMut(u32, &mut JOYINFOEX) -> u32) -> [bool; 16 * 36] {
        let mut keys = [false; 16 * 36];
        for (index, state) in self.states.iter_mut().enumerate() {
            // The native reader still converts its cached state if WinMM fails.
            read(index as u32, state);
            let pad = &mut keys[index * 36..][..36];
            pad[0] = state.dwYpos < 0x7fff;
            pad[1] = state.dwYpos > 0x7fff;
            pad[2] = state.dwXpos < 0x7fff;
            pad[3] = state.dwXpos > 0x7fff;
            for (button, down) in pad[4..].iter_mut().enumerate() {
                *down = state.dwButtons & (1 << button) != 0;
            }
        }
        keys
    }
}

pub fn system_time() -> i64 {
    unsafe { i64::from(timeGetTime()) }
}

/// The processor count from GetSystemInfo, which sizes the drawing threads.
pub fn processor_count() -> u32 {
    let mut info: SYSTEM_INFO = unsafe { std::mem::zeroed() };
    unsafe { GetSystemInfo(&mut info) };
    info.dwNumberOfProcessors
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn region_data(size: (u32, u32), rgba: &[u8]) -> io::Result<Vec<u32>> {
    if size.0 == 0
        || size.1 == 0
        || size.0 > i32::MAX as u32
        || size.1 > i32::MAX as u32
        || u64::from(size.0) * u64::from(size.1) * 4 != rgba.len() as u64
    {
        return Err(io::Error::other("invalid window region bitmap"));
    }
    let mut data = vec![32, 1, 0, 32, 0, 0, size.0, size.1];
    // The native GetDIBits loop excludes the final bitmap row.
    for y in 0..size.1.saturating_sub(1) {
        let row = &rgba[y as usize * size.0 as usize * 4..][..size.0 as usize * 4];
        let mut x = 0;
        while x < size.0 {
            let black = |x: u32| row[x as usize * 4..][..3] == [0, 0, 0];
            if black(x) {
                x += 1;
                continue;
            }
            let left = x;
            while x < size.0 && !black(x) {
                x += 1;
            }
            data.extend_from_slice(&[left, y, x, y + 1]);
            data[2] += 1;
            if data[2] >= 2000 {
                return Err(io::Error::other("window region rectangle limit"));
            }
        }
    }
    data[3] = (data.len() * 4) as u32;
    Ok(data)
}

// The CRT sets the x87 to 53 bits, so the sizing arithmetic is plain f64
// (555 0x473fce and 0x45e2d0, 481 0x46ff8e). FISTP stores i32::MIN when the
// truncated value does not fit.
fn rounded(value: f64) -> i32 {
    let value = (value + 0.5).trunc();
    if (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value) {
        value as i32
    } else {
        i32::MIN
    }
}

fn constrain_sizing(part: usize, rect: &mut RECT, canvas: (u32, u32), decoration: (i32, i32)) {
    let width = rect
        .right
        .wrapping_sub(rect.left)
        .wrapping_sub(decoration.0);
    let height = rect
        .bottom
        .wrapping_sub(rect.top)
        .wrapping_sub(decoration.1);
    let ratio = f64::from(canvas.0) / f64::from(canvas.1);
    let dx = rounded(f64::from(height) * ratio).wrapping_sub(width);
    let dy = rounded(f64::from(width) / ratio).wrapping_sub(height);
    match part as u32 {
        WMSZ_LEFT | WMSZ_RIGHT => rect.bottom = rect.bottom.wrapping_add(dy),
        WMSZ_TOP | WMSZ_BOTTOM => rect.right = rect.right.wrapping_add(dx),
        WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT if dx > 0 => rect.left = rect.left.wrapping_sub(dx),
        WMSZ_TOPRIGHT | WMSZ_BOTTOMRIGHT if dx > 0 => rect.right = rect.right.wrapping_add(dx),
        WMSZ_TOPLEFT | WMSZ_TOPRIGHT => rect.top = rect.top.wrapping_sub(dy),
        WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT => rect.bottom = rect.bottom.wrapping_add(dy),
        _ => {}
    }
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
            if msg == WM_NCLBUTTONDOWN && wparam as u32 == HTCAPTION {
                events.caption_started.set(Some(timeGetTime()));
                if events.caption_sound_pause.load(Ordering::Relaxed) {
                    events.sound_pause.store(true, Ordering::Relaxed);
                }
            } else if matches!(msg, WM_NCLBUTTONUP | WM_LBUTTONUP | WM_EXITSIZEMOVE) {
                finish_caption(events, timeGetTime());
            }
            match msg {
                WM_COMMAND => {
                    if let Some(slot) = events.menu_command.borrow().as_ref() {
                        slot.set(i64::from(wparam as u16));
                    }
                }
                WM_ACTIVATE => {
                    events
                        .sound_active
                        .store(wparam as u16 != 0, Ordering::Relaxed);
                }
                WM_CLOSE => {
                    if events.close_mode.get().is_some() {
                        DestroyWindow(hwnd);
                    } else {
                        events.close.set(true);
                    }
                    return 0;
                }
                WM_DESTROY => {
                    events.destroyed.set(true);
                    if events.close_mode.get().is_some_and(|mode| mode != 3) {
                        events.exit_requested.set(true);
                        PostQuitMessage(0);
                    }
                    return 0;
                }
                WM_SETCURSOR if lparam as u16 == HTCLIENT as u16 => {
                    SetCursor(cursor(events));
                    return 1;
                }
                // Caption buttons and moving/sizing use the native modal loop.
                // It supplies the system's pressed appearance and edge snapping.
                WM_SYSCOMMAND if wparam as u32 == 30001 && events.size_reset_command.get() => {
                    if let Some(slot) = events.menu_command.borrow().as_ref() {
                        slot.set(30001);
                        return 0;
                    }
                }
                WM_SYSCOMMAND => match (wparam as u32) & 0xfff0 {
                    SC_CLOSE => match events.close_mode.get() {
                        Some(0) => {
                            events.close_requested.set(true);
                            return 0;
                        }
                        Some(1) => {
                            events.close.set(true);
                            return 0;
                        }
                        Some(2) => events.exit_requested.set(true),
                        _ => {}
                    },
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
                    SC_SCREENSAVE if events.block_screensaver.get() => return 0,
                    _ => {}
                },
                WM_MOUSEWHEEL => {
                    events.wheel.set((wparam >> 16) as i16);
                    return 0;
                }
                WM_MOUSEMOVE => {
                    events.moved.set(true);
                    return 0;
                }
                WM_KEYDOWN => {
                    events.key_pressed.set(u8::try_from(wparam).ok());
                }
                WM_SYSKEYDOWN
                    if wparam == usize::from(VK_F10) || wparam == usize::from(VK_MENU) =>
                {
                    return 0;
                }
                WM_KILLFOCUS | WM_CANCELMODE => {
                    if events.buttons.get() != 0 && GetCapture() == hwnd {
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
                    if msg == WM_LBUTTONDOWN
                        && events
                            .drag_mask
                            .borrow()
                            .as_ref()
                            .is_some_and(|mask| mask.contains(events.logical_cursor.get()))
                    {
                        events.client_drag.set(Some(lparam));
                        return 0;
                    }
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
                    events.buttons.set(0);
                }
                WM_SIZING if let Some(canvas) = events.resize_canvas.get() => {
                    if let Some(rect) = (lparam as *mut RECT).as_mut() {
                        let mut frame = RECT {
                            right: 320,
                            bottom: 240,
                            ..RECT::default()
                        };
                        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                        let extended = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                        if AdjustWindowRectEx(&mut frame, style, 0, extended) != 0 {
                            constrain_sizing(
                                wparam,
                                rect,
                                canvas,
                                (
                                    frame.right - frame.left - 320,
                                    frame.bottom - frame.top - 240,
                                ),
                            );
                        }
                    }
                }
                WM_SIZE => {
                    let size = (lparam as u16 as i32, (lparam >> 16) as u16 as i32);
                    let minimized = wparam == SIZE_MINIMIZED as usize;
                    if events.movie_lock.get() && !minimized && events.movie_client.get().is_none()
                    {
                        events.movie_client.set(Some(size));
                    }
                    if let Some((width, height)) =
                        crate::movie::restore_client(events.movie_client.get(), size, minimized)
                    {
                        let mut rect = RECT {
                            right: width,
                            bottom: height,
                            ..RECT::default()
                        };
                        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                        let extended = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                        if AdjustWindowRectEx(
                            &mut rect,
                            style,
                            !GetMenu(hwnd).is_null() as i32,
                            extended,
                        ) != 0
                        {
                            SetWindowPos(
                                hwnd,
                                null_mut(),
                                0,
                                0,
                                rect.right - rect.left,
                                rect.bottom - rect.top,
                                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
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
                    events.sound_active.store(false, Ordering::Relaxed);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                _ => {}
            }
            // A regression must report entry to the native modal loop instead
            // of letting DefWindowProc block the test thread.
            #[cfg(any(test, feature = "testing"))]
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
                                | SC_MONITORPOWER
                                | SC_SCREENSAVE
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

fn finish_caption(events: &Events, now: u32) {
    events.sound_pause.store(false, Ordering::Relaxed);
    if let Some(start) = events.caption_started.take() {
        events.caption_pause.set(
            events
                .caption_pause
                .get()
                .wrapping_add(now.wrapping_sub(start)),
        );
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
        let viewport = cached
            .as_ref()
            .and_then(|image| image_viewport(hwnd, events, image.size, size));
        if let Some(view) = viewport {
            // Native main-window paints update these globals on cached
            // WM_PAINT redraws too. Ordinary windowed paints reset them.
            let centered =
                IsZoomed(hwnd) != 0 || GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_POPUP != 0;
            events
                .menu_offset
                .set(if centered { (view.x, view.y) } else { (0, 0) });
        }
        if events.client_dirty.get() {
            if FillRect(buffer.dc, &rect, GetStockObject(BLACK_BRUSH)) == 0 {
                return;
            }
            if let Some(image) = cached.as_ref() {
                let Some(view) = viewport else {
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

unsafe fn image_viewport(
    hwnd: HWND,
    events: &Events,
    logical: (u32, u32),
    client: (i32, i32),
) -> Option<Viewport> {
    unsafe {
        // Maximized windows always contain the canvas, regardless of yscfg.
        if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_POPUP == 0 {
            return Viewport::fit(logical, client);
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..MONITORINFO::default()
        };
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let limit = (
            info.rcMonitor.right - info.rcMonitor.left,
            info.rcMonitor.bottom - info.rcMonitor.top,
        );
        Viewport::scaled(logical, client, limit, events.scale_mode.get().unwrap_or(1))
    }
}

/// Helpers for tests, also those of other crates.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use super::*;
    pub use crate::files::file_system;
    pub use crate::paths::testing_ansi_bytes as ansi_bytes;

    thread_local! {
        static INPUT_ANSWER: RefCell<Option<Option<String>>> = const { RefCell::new(None) };
        static DIALOG_CLOSE: Cell<Option<(HWND, i32)>> = const { Cell::new(None) };
        static DIALOG_ANSWER: Cell<Option<i32>> = const { Cell::new(None) };
        static DIALOG_CALL: RefCell<Option<DialogCall>> = const { RefCell::new(None) };
        static FIXED_GAMEPADS: Cell<bool> = const { Cell::new(false) };
    }

    /// Arguments supplied at the most recent message-box API boundary.
    #[derive(Debug)]
    pub struct DialogCall {
        pub text: String,
        pub caption: String,
        pub flags: u32,
    }

    pub(super) fn record_dialog(text: &str, caption: &str, flags: u32) {
        DIALOG_CALL.with(|call| {
            *call.borrow_mut() = Some(DialogCall {
                text: text.to_owned(),
                caption: caption.to_owned(),
                flags,
            });
        });
    }

    pub fn take_dialog_call() -> Option<DialogCall> {
        assert_hidden_desktop();
        DIALOG_CALL.with(|call| call.borrow_mut().take())
    }

    /// Declares a dialog result without closing its owner or opening modal UI.
    pub fn answer_next_dialog(answer: i32) {
        assert_hidden_desktop();
        DIALOG_CLOSE.with(|close| assert!(close.get().is_none()));
        DIALOG_ANSWER.with(|pending| assert!(pending.replace(Some(answer)).is_none()));
    }

    /// Closes an owned fixture at the next dialog API boundary.
    pub fn close_during_next_dialog(window: &Window, answer: i32) {
        assert_hidden_desktop();
        assert!(!window.destroyed());
        DIALOG_ANSWER.with(|pending| assert!(pending.get().is_none()));
        DIALOG_CLOSE.with(|close| assert!(close.replace(Some((window.handle, answer))).is_none()));
    }

    pub(super) fn answer_dialog() -> Option<i32> {
        DIALOG_CLOSE
            .with(Cell::take)
            .map(|(window, answer)| {
                close_owned_window(window);
                answer
            })
            .or_else(|| DIALOG_ANSWER.with(Cell::take))
    }

    pub(super) fn close_owned_window(window: HWND) {
        assert_hidden_desktop();
        unsafe {
            let mut process = 0;
            let thread = GetWindowThreadProcessId(window, &mut process);
            assert_eq!(
                thread,
                windows_sys::Win32::System::Threading::GetCurrentThreadId()
            );
            assert_eq!(
                process,
                windows_sys::Win32::System::Threading::GetCurrentProcessId()
            );
            SendMessageW(window, WM_CLOSE, 0, 0);
        }
    }

    pub struct FixedGamepads(bool);

    impl Drop for FixedGamepads {
        fn drop(&mut self) {
            FIXED_GAMEPADS.with(|fixed| fixed.set(self.0));
        }
    }

    pub(super) fn gamepads_are_fixed() -> bool {
        FIXED_GAMEPADS.with(Cell::get)
    }

    pub fn fix_gamepads(pads: &mut Gamepads, states: &[(u32, u32, u32)]) -> FixedGamepads {
        pads.states = states
            .iter()
            .map(|&(x, y, buttons)| JOYINFOEX {
                dwSize: 52,
                dwFlags: 0x83,
                dwXpos: x,
                dwYpos: y,
                dwButtons: buttons,
                ..JOYINFOEX::default()
            })
            .collect();
        FixedGamepads(FIXED_GAMEPADS.with(|fixed| fixed.replace(true)))
    }

    pub fn answer_next_input(text: Option<&str>) {
        INPUT_ANSWER.with(|answer| *answer.borrow_mut() = Some(text.map(str::to_owned)));
    }

    pub(super) fn expects_input() -> bool {
        INPUT_ANSWER.with(|answer| answer.borrow().is_some())
    }

    pub(super) unsafe fn input_ready(dialog: HWND, edit: HWND) {
        if let Some(answer) = INPUT_ANSWER.with(|answer| answer.borrow_mut().take()) {
            unsafe {
                let close = GetMenuState(GetSystemMenu(dialog, 0), SC_CLOSE, MF_BYCOMMAND);
                assert_eq!(close & (MF_DISABLED | MF_GRAYED), MF_DISABLED | MF_GRAYED);
                let focus = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus();
                assert_eq!(focus, edit);
                // Only the button closes it.
                SendMessageW(dialog, WM_COMMAND, 2, 0);
                let state = GetWindowLongPtrW(dialog, GWLP_USERDATA) as *const InputDialog;
                assert!((*state).text.is_none());
                if let Some(text) = answer {
                    SendMessageW(edit, EM_SETSEL, 0, -1);
                    SendMessageW(edit, WM_CLEAR, 0, 0);
                    for unit in text.encode_utf16() {
                        SendMessageW(edit, WM_CHAR, usize::from(unit), 0);
                    }
                }
                PostMessageW(dialog, WM_COMMAND, 1, 0);
            }
        }
    }

    #[derive(Debug, PartialEq)]
    pub struct CursorSnapshot {
        pub size: (u32, u32),
        pub hotspot: (u32, u32),
        pub rgba: Vec<u8>,
    }

    pub fn cursor_image(window: &Window) -> io::Result<CursorSnapshot> {
        unsafe {
            let mut info = ICONINFO::default();
            ok(GetIconInfo(window.events.cursor.get(), &mut info))?;
            let read = || {
                let mut bitmap = BITMAP::default();
                if GetObjectW(
                    info.hbmColor,
                    std::mem::size_of::<BITMAP>() as i32,
                    (&raw mut bitmap).cast(),
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                let mut pixels = vec![0; bitmap.bmWidth as usize * bitmap.bmHeight as usize * 4];
                let mut header = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: bitmap.bmWidth,
                        biHeight: -bitmap.bmHeight,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..BITMAPINFOHEADER::default()
                    },
                    ..BITMAPINFO::default()
                };
                let dc = GetDC(window.handle);
                let result = GetDIBits(
                    dc,
                    info.hbmColor,
                    0,
                    bitmap.bmHeight as u32,
                    pixels.as_mut_ptr().cast(),
                    &mut header,
                    DIB_RGB_COLORS,
                );
                ReleaseDC(window.handle, dc);
                if result == 0 {
                    return Err(io::Error::last_os_error());
                }
                for pixel in pixels.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
                Ok(CursorSnapshot {
                    size: (bitmap.bmWidth as u32, bitmap.bmHeight as u32),
                    hotspot: (info.xHotspot, info.yHotspot),
                    rgba: pixels,
                })
            };
            let result = read();
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
            result
        }
    }

    pub fn maximize_button(window: &Window) -> bool {
        unsafe { GetWindowLongW(window.handle, GWL_STYLE) as u32 & WS_MAXIMIZEBOX != 0 }
    }

    pub fn cursor_handle(window: &Window) -> usize {
        window.events.cursor.get() as usize
    }

    /// Reads the cursor selected by the owned window's client-area handler.
    pub fn client_cursor(window: &Window) -> usize {
        assert_hidden_desktop();
        unsafe {
            SendMessageW(
                window.handle,
                WM_SETCURSOR,
                window.handle as usize,
                HTCLIENT as isize,
            );
            GetCursor() as usize
        }
    }

    pub fn has_focus(window: &Window) -> bool {
        unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() == window.handle }
    }

    pub fn set_active(window: &Window, active: bool) {
        window.events.active_override.set(Some(active));
        window.events.sound_active.store(active, Ordering::Relaxed);
    }

    pub fn send_mouse_move(window: &Window) {
        unsafe {
            SendMessageW(window.handle, WM_MOUSEMOVE, 0, 0);
        }
    }

    pub fn press_left(window: &Window) {
        unsafe {
            SendMessageW(window.handle, WM_LBUTTONDOWN, 0, 0);
        }
    }

    pub fn release_left(window: &Window) {
        unsafe {
            SendMessageW(window.handle, WM_LBUTTONUP, 0, 0);
        }
    }

    /// What GetKeyboardState reports on this thread until the next call.
    pub fn hold_keys(keys: &[u8]) {
        let mut state = [0; 256];
        for &key in keys {
            state[usize::from(key)] = 0x80;
        }
        unsafe {
            ok(windows_sys::Win32::UI::Input::KeyboardAndMouse::SetKeyboardState(state.as_ptr()))
                .unwrap();
        }
    }

    /// Counts the modal move loops instead of entering them.
    pub fn count_modal_loops(window: &Window) {
        window.events.modal_defaults.set(Some(0));
    }

    pub fn modal_loops(window: &Window) -> u32 {
        window.events.modal_defaults.get().unwrap()
    }

    pub fn press_caption_before(window: &Window, millis: u32) {
        let pressed = unsafe { timeGetTime() }.wrapping_sub(millis);
        window.events.caption_started.set(Some(pressed));
    }

    /// The client size after the right edge has been dragged to `width`.
    pub fn size_by_right_edge(window: &Window, width: i32) -> (i32, i32) {
        unsafe {
            let style = GetWindowLongW(window.handle, GWL_STYLE) as u32;
            let extended = GetWindowLongW(window.handle, GWL_EXSTYLE) as u32;
            let mut rect = RECT {
                right: width,
                bottom: 100,
                ..RECT::default()
            };
            ok(AdjustWindowRectEx(&mut rect, style, 0, extended)).unwrap();
            let height = rect.bottom - rect.top;
            let at = (&raw mut rect) as LPARAM;
            SendMessageW(window.handle, WM_SIZING, WMSZ_RIGHT as usize, at);
            (width, rect.bottom - rect.top - height + 100)
        }
    }

    pub fn region_contains(window: &Window, point: (i32, i32)) -> Option<bool> {
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            let result = (GetWindowRgn(window.handle, region) != 0)
                .then(|| PtInRegion(region, point.0, point.1) != 0);
            DeleteObject(region);
            result
        }
    }

    pub fn drag_hit(window: &Window, point: (i32, i32)) -> bool {
        window
            .events
            .drag_mask
            .borrow()
            .as_ref()
            .is_some_and(|mask| mask.contains(point))
    }

    /// The frame received by the real HWND presenter, in RGBA byte order.
    pub fn presented_frame(window: &Window) -> Option<((u32, u32), Vec<u8>)> {
        window.events.image.borrow().as_ref().map(|image| {
            let mut rgba = image.bgra.clone();
            for pixel in rgba.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
                pixel[3] = 255;
            }
            (image.size, rgba)
        })
    }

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
        pub(super) fn SetThreadDesktop(desktop: *mut c_void) -> BOOL;
        fn GetThreadDesktop(thread: u32) -> *mut c_void;
        fn GetUserObjectInformationW(
            object: *mut c_void,
            index: i32,
            information: *mut c_void,
            length: u32,
            needed: *mut u32,
        ) -> BOOL;
        #[cfg(test)]
        pub(super) fn OpenDesktopW(
            name: *const u16,
            flags: u32,
            inherit: BOOL,
            access: u32,
        ) -> *mut c_void;
        #[cfg(test)]
        pub(super) fn CloseDesktop(desktop: *mut c_void) -> BOOL;
    }

    #[link(name = "imm32")]
    unsafe extern "system" {
        fn ImmDisableIME(thread: u32) -> BOOL;
    }

    pub(super) fn current_desktop_name() -> Option<String> {
        let mut name = [0u16; 128];
        let mut needed = 0;
        unsafe {
            let desktop =
                GetThreadDesktop(windows_sys::Win32::System::Threading::GetCurrentThreadId());
            if desktop.is_null()
                || GetUserObjectInformationW(
                    desktop,
                    2,
                    name.as_mut_ptr().cast(),
                    std::mem::size_of_val(&name) as u32,
                    &mut needed,
                ) == 0
            {
                return None;
            }
        }
        let end = name.iter().position(|&unit| unit == 0)?;
        String::from_utf16(&name[..end])
            .ok()
            .filter(|name| !name.is_empty())
    }

    /// Checks the actual GUI thread before any test window can be created.
    pub fn assert_hidden_desktop() {
        assert!(
            current_desktop_name()
                .as_deref()
                .is_some_and(|name| !name.eq_ignore_ascii_case("Default")),
            "Window tests require a hidden desktop; use testing::on_hidden_desktop with testdesk.py"
        );
    }

    /// Keep the shared Win32 class and GUI-thread teardown isolated between tests.
    pub fn on_hidden_desktop(test: impl FnOnce() + Send + 'static) {
        static WINDOWS: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let gate = WINDOWS.lock().unwrap_or_else(|error| error.into_inner());
        let outcome = std::thread::spawn(move || {
            use_hidden_desktop();
            test();
        })
        .join();
        // Thread exit performs Win32 cleanup after the test's locals are dropped.
        drop(gate);
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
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
            assert_hidden_desktop();
            return;
        }
        // dwm keeps a full-screen visual for every desktop ever created, even
        // after CloseDesktop, so a test process creates only one.
        static DESKTOP: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        unsafe {
            let desktop = *DESKTOP.get_or_init(|| {
                let name = std::env::var_os("YURIS_TEST_DESKTOP").map_or_else(
                    || format!("yuris-tests-{}", std::process::id()),
                    |name| {
                        let name = name
                            .into_string()
                            .expect("YURIS_TEST_DESKTOP must be ASCII");
                        assert!(
                            name.starts_with("yuris-tests-")
                                && name.len() <= 96
                                && name
                                    .bytes()
                                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
                            "YURIS_TEST_DESKTOP must start with yuris-tests-"
                        );
                        name
                    },
                );
                let name = wide(&name);
                let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, 0x01ff, null());
                assert!(!desktop.is_null(), "{}", io::Error::last_os_error());
                desktop as usize
            });
            ok(SetThreadDesktop(desktop as *mut c_void)).unwrap();
            // Activating a window there can block in the input method.
            ImmDisableIME(0);
        }
        assert_hidden_desktop();
    }

    /// Posts a direct close message to the owned window.
    pub fn post_close(window: &Window) {
        assert_hidden_desktop();
        unsafe {
            PostMessageW(window.handle, WM_CLOSE, 0, 0);
        }
    }

    /// Queries the owned HWND without dispatching or creating a window.
    pub fn window_exists(window: &Window) -> bool {
        assert_hidden_desktop();
        unsafe { IsWindow(window.handle) != 0 }
    }

    /// Reads the title of the owned HWND without dispatching messages.
    pub fn window_caption(window: &Window) -> String {
        assert_hidden_desktop();
        unsafe {
            let size = GetWindowTextLengthW(window.handle) + 1;
            let mut text = vec![0; size as usize];
            let count = GetWindowTextW(window.handle, text.as_mut_ptr(), size);
            String::from_utf16(&text[..count as usize]).unwrap()
        }
    }

    /// Posts a command to this owned window without global input.
    pub fn post_menu_command(window: &Window, command: u32) {
        window.post_menu_command(command).unwrap();
    }

    /// Posts a system command to an owned fixture without global input.
    pub fn post_system_command(window: &Window, command: u32) {
        assert_hidden_desktop();
        unsafe {
            ok(PostMessageW(
                window.handle,
                WM_SYSCOMMAND,
                command as usize,
                0,
            ))
        }
        .unwrap();
    }

    #[derive(Debug)]
    pub struct MenuItem {
        pub name: String,
        pub kind: u32,
        pub state: u32,
        pub code: u32,
        pub children: Option<Vec<MenuItem>>,
    }

    #[derive(Debug)]
    pub struct MenuState {
        pub handle: usize,
        pub valid: bool,
        pub items: Vec<MenuItem>,
    }

    /// Reads the real menu attached to this owned window.
    fn menu_state(handle: HMENU) -> io::Result<MenuState> {
        fn items(handle: HMENU, depth: usize) -> io::Result<Vec<MenuItem>> {
            if depth > 128 {
                return Err(io::Error::other("test menu exceeds recursion bound"));
            }
            let count = unsafe { GetMenuItemCount(handle) };
            if !(0..=4096).contains(&count) {
                return Err(io::Error::other("test menu exceeds item bound"));
            }
            let mut result = Vec::new();
            for index in 0..count {
                let mut text = [0u16; 512];
                let mut item = MENUITEMINFOW {
                    cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING,
                    dwTypeData: text.as_mut_ptr(),
                    cch: (text.len() - 1) as u32,
                    ..Default::default()
                };
                unsafe { ok(GetMenuItemInfoW(handle, index as u32, 1, &mut item))? };
                result.push(MenuItem {
                    name: String::from_utf16_lossy(&text[..(item.cch as usize).min(text.len())]),
                    kind: item.fType,
                    state: item.fState,
                    code: item.wID,
                    children: if item.hSubMenu.is_null() {
                        None
                    } else {
                        Some(items(item.hSubMenu, depth + 1)?)
                    },
                });
            }
            Ok(result)
        }
        let valid = unsafe { IsMenu(handle) != 0 };
        Ok(MenuState {
            handle: handle as usize,
            valid,
            items: if valid { items(handle, 0)? } else { Vec::new() },
        })
    }

    pub fn menu(window: &Window) -> io::Result<MenuState> {
        menu_state(unsafe { GetMenu(window.handle) })
    }

    pub fn system_menu(window: &Window) -> io::Result<MenuState> {
        menu_state(unsafe { GetSystemMenu(window.handle, 0) })
    }

    pub fn menu_bank(bank: &MenuBank) -> io::Result<MenuState> {
        menu_state(bank.root)
    }

    #[derive(Debug)]
    pub struct PopupCall {
        pub point: (i32, i32),
        pub command: u32,
        pub presented_size: Option<(u32, u32)>,
    }

    /// Supplies this test window's pointer and modal result without global input.
    pub fn popup_input(window: &Window, point: (i32, i32), command: u32) {
        window.events.popup_pointer.set(Some(point));
        window.events.popup_result.set(Some(command));
    }

    /// Closes this owned fixture at the next popup API boundary.
    pub fn close_during_next_popup(window: &Window, point: (i32, i32), command: u32) {
        assert_hidden_desktop();
        assert!(!window.destroyed());
        popup_input(window, point, command);
        window.events.popup_close.set(true);
    }

    pub fn take_popup_calls(window: &Window) -> Vec<PopupCall> {
        window.events.popup_calls.take()
    }

    /// Reads the composed client bitmap without capturing another window.
    pub fn client_pixel(window: &Window, point: (i32, i32)) -> io::Result<u32> {
        let client = window.events.client.borrow();
        let buffer = client
            .as_ref()
            .ok_or_else(|| io::Error::other("client has not been painted"))?;
        let pixel = unsafe { GetPixel(buffer.dc, point.0, point.1) };
        if pixel == CLR_INVALID {
            return Err(io::Error::other("client pixel is outside the bitmap"));
        }
        Ok(pixel)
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
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_F4;

    thread_local! {
        static WINDOW_FILLS: Cell<(HWND, u32)> = const { Cell::new((null_mut(), 0)) };
        static FLASH_CALLS: RefCell<Vec<(HWND, u32, u32, u32)>> = const { RefCell::new(Vec::new()) };
        static JOY_DEVICE_COUNT: Cell<Option<u32>> = const { Cell::new(None) };
        static EDIT_LIMIT_CALLS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
        static FORBID_WINDOW_CREATION: Cell<bool> = const { Cell::new(false) };
        static POPUP_TIMER: Cell<(u8, bool)> = const { Cell::new((0, false)) };
        static POPUP_API_CALLS: RefCell<Vec<(u32, i32, i32, usize)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) unsafe fn tracked_track_popup(
        menu: HMENU,
        flags: TRACK_POPUP_MENU_FLAGS,
        x: i32,
        y: i32,
        reserved: i32,
        window: HWND,
        rect: *const RECT,
    ) -> BOOL {
        assert!(
            !FORBID_WINDOW_CREATION.get(),
            "popup creation reached the guard probe"
        );
        POPUP_API_CALLS.with_borrow_mut(|calls| calls.push((flags, x, y, window as usize)));
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::TrackPopupMenu(
                menu, flags, x, y, reserved, window, rect,
            )
        }
    }

    unsafe extern "system" fn popup_timer(window: HWND, _: u32, timer: usize, _: u32) {
        let (stage, choose) = POPUP_TIMER.get();
        POPUP_TIMER.set((stage + 1, choose));
        unsafe {
            if choose && stage < 2 {
                PostMessageW(window, WM_KEYDOWN, if stage == 0 { 0x28 } else { 0x0d }, 0);
            } else {
                KillTimer(window, timer);
                EndMenu();
            }
        }
    }

    fn native_popup(choose: bool) {
        testing::on_hidden_desktop(move || {
            let window = Window::open("Hidden popup", (64, 48)).unwrap();
            let mut menu = MenuBank::default();
            menu.prepare_popup(vec![MenuItem {
                name: b"Item".to_vec(),
                enabled: true,
                checked: false,
                code: 0x1234_9876,
                children: None,
            }])
            .unwrap();
            POPUP_TIMER.set((0, choose));
            POPUP_API_CALLS.with_borrow_mut(Vec::clear);
            let timer = unsafe { SetTimer(window.handle, 0, 20, Some(popup_timer)) };
            assert_ne!(timer, 0);
            let command = menu.track_popup(&window, (100, 100));
            unsafe { KillTimer(window.handle, timer) };
            assert!(
                POPUP_TIMER.get().0 > 0,
                "the real popup modal loop did not run"
            );
            assert_eq!(command, if choose { 0x1234_9876 } else { 0 });
            POPUP_API_CALLS.with_borrow(|calls| {
                assert_eq!(*calls, [(0x102, 100, 100, window.handle as usize)])
            });
        });
    }

    #[test]
    fn popup_native_cancel_returns_zero_without_global_input() {
        native_popup(false);
    }

    #[test]
    fn popup_native_selection_returns_the_full_command_without_global_input() {
        native_popup(true);
    }

    #[test]
    fn popup_replacement_and_drop_destroy_their_bank_without_changing_the_bar() {
        testing::on_hidden_desktop(|| {
            let window = Window::open("Hidden popup ownership", (64, 48)).unwrap();
            let mut bar = MenuBank::default();
            bar.bind(&window, Some(&[]), true).unwrap();
            let bar_handle = unsafe { GetMenu(window.handle) };
            let last;
            {
                let mut popup = MenuBank::default();
                popup.prepare_popup(vec![]).unwrap();
                let previous = popup.root;
                assert_ne!(unsafe { IsMenu(previous) }, 0);
                popup.prepare_popup(vec![]).unwrap();
                last = popup.root;
                assert_ne!(unsafe { IsMenu(last) }, 0);
                assert_eq!(unsafe { IsMenu(previous) }, 0);
                assert_eq!(unsafe { GetMenu(window.handle) }, bar_handle);
                assert_ne!(unsafe { IsMenu(bar_handle) }, 0);
            }
            assert_eq!(unsafe { IsMenu(last) }, 0);
            assert_eq!(unsafe { GetMenu(window.handle) }, bar_handle);
            assert_ne!(unsafe { IsMenu(bar_handle) }, 0);
        });
    }

    // The default-desktop regression must never reach the real window API,
    // including when the production guard or its owner call is removed.
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn tracked_create_window(
        extended: WINDOW_EX_STYLE,
        class: *const u16,
        caption: *const u16,
        style: WINDOW_STYLE,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: HWND,
        menu: HMENU,
        instance: HINSTANCE,
        parameter: *const c_void,
    ) -> HWND {
        assert!(
            !FORBID_WINDOW_CREATION.get(),
            "window creation reached the guard probe"
        );
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::CreateWindowExW(
                extended, class, caption, style, x, y, width, height, parent, menu, instance,
                parameter,
            )
        }
    }

    fn default_desktop_guard_probe(owner: u8) -> Option<String> {
        let (desktop, message) = std::thread::spawn(move || {
            let desktop = unsafe { testing::OpenDesktopW(w!("Default"), 0, 0, 0x01ff) };
            assert!(!desktop.is_null());
            assert_ne!(unsafe { testing::SetThreadDesktop(desktop) }, 0);
            assert_eq!(testing::current_desktop_name().as_deref(), Some("Default"));
            FORBID_WINDOW_CREATION.set(true);
            let result = std::panic::catch_unwind(|| {
                if owner == 2 {
                    let window = std::mem::ManuallyDrop::new(Window {
                        handle: null_mut(),
                        events: Box::default(),
                        normal_style: 0,
                        fullscreen: None,
                    });
                    MenuBank::default().track_popup(&window, (0, 0));
                } else if owner == 1 {
                    let _ = Window::open("Guard probe", (1, 1));
                } else {
                    testing::assert_hidden_desktop();
                }
            });
            let message = result.err().and_then(|panic| {
                panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            });
            (desktop as usize, message)
        })
        .join()
        .unwrap();
        assert_ne!(unsafe { testing::CloseDesktop(desktop as *mut c_void) }, 0);
        message
    }

    #[test]
    fn hidden_desktop_guard_rejects_default_without_creating_a_window() {
        let message = default_desktop_guard_probe(0);
        assert!(
            message
                .as_deref()
                .is_some_and(|s| s.contains("testdesk.py")),
            "{message:?}"
        );
    }

    #[test]
    fn hidden_desktop_guard_reaches_the_window_creation_owner() {
        let message = default_desktop_guard_probe(1);
        assert!(
            message
                .as_deref()
                .is_some_and(|s| s.contains("testdesk.py")),
            "{message:?}"
        );
    }

    #[test]
    fn popup_default_desktop_is_rejected_before_the_native_modal_api() {
        let message = default_desktop_guard_probe(2).unwrap_or_default();
        assert!(message.contains("testdesk.py"), "{message}");
    }

    pub(super) unsafe fn tracked_joy_get_num_devs() -> u32 {
        JOY_DEVICE_COUNT
            .with(Cell::get)
            .unwrap_or_else(|| unsafe { windows_sys::Win32::Media::Multimedia::joyGetNumDevs() })
    }

    pub(super) unsafe fn tracked_send_message(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == EM_LIMITTEXT {
            EDIT_LIMIT_CALLS.with(|calls| calls.borrow_mut().push(wparam));
        }
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(hwnd, msg, wparam, lparam)
        }
    }

    pub(super) unsafe fn tracked_flash_window_ex(info: *const FLASHWINFO) -> BOOL {
        unsafe {
            FLASH_CALLS.with(|calls| {
                calls.borrow_mut().push((
                    (*info).hwnd,
                    (*info).dwFlags,
                    (*info).uCount,
                    (*info).dwTimeout,
                ))
            });
            windows_sys::Win32::UI::WindowsAndMessaging::FlashWindowEx(info)
        }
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

    fn same_rect(a: &RECT, b: &RECT) -> bool {
        (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
    }

    fn packed(x: i32, y: i32) -> LPARAM {
        ((y as u16 as u32) << 16 | x as u16 as u32) as isize
    }

    #[test]
    fn sizing_rounds_to_53_bits_like_the_original_fpu_mode() {
        // 59 / 14 * 7 is 29.5 in 53 bits and just below it in 64 bits.
        let mut rect = RECT {
            right: 30,
            bottom: 7,
            ..RECT::default()
        };
        constrain_sizing(WMSZ_BOTTOM as usize, &mut rect, (59, 14), (0, 0));
        assert_eq!((rect.right, rect.bottom), (30, 7));
    }

    #[test]
    fn c3_caption_doubleclick_reaches_the_native_handler() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS caption doubleclick", (320, 200)).unwrap();
            window.events.modal_defaults.set(Some(0));
            unsafe {
                SendMessageW(window.handle, WM_NCLBUTTONDBLCLK, HTCAPTION as usize, 0);
            }
            assert_eq!(window.events.modal_defaults.get(), Some(1));
        });
    }

    #[test]
    fn c3_cursor_preserves_different_top_and_bottom_rows() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS cursor rows", (320, 200)).unwrap();
            let rgba = [
                17, 31, 71, 255, 23, 43, 83, 255, 101, 149, 197, 255, 131, 181, 229, 255,
            ];
            window.set_cursor_image((2, 2), (0, 0), &rgba).unwrap();
            assert_eq!(testing::cursor_image(&window).unwrap().rgba, rgba);
        });
    }

    #[test]
    fn c3_region_accepts_green_and_blue_without_alpha() {
        testing::on_hidden_desktop(move || {
            let rgba = [
                0, 17, 0, 0, 0, 0, 23, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ];
            assert_eq!(
                region_data((3, 2), &rgba).unwrap(),
                [32, 1, 1, 48, 0, 0, 3, 2, 0, 0, 2, 1]
            );
        });
    }

    #[test]
    fn c3_pad_initialization_keeps_size_flags_and_device_limit() {
        testing::on_hidden_desktop(move || {
            for (reported, expected) in [(0, 0), (1, 1), (16, 16), (17, 16)] {
                let pads = JOY_DEVICE_COUNT.with(|count| {
                    let previous = count.replace(Some(reported));
                    let pads = Gamepads::new();
                    count.set(previous);
                    pads
                });
                assert_eq!(pads.states.len(), expected, "reported={reported}");
                for state in pads.states {
                    let (size, flags) = (state.dwSize, state.dwFlags);
                    assert_eq!(size, 52);
                    assert_eq!(flags, 0x83);
                    assert_eq!((state.dwXpos, state.dwYpos, state.dwButtons), (0, 0, 0));
                }
            }
        });
    }

    #[test]
    fn c3_input_limit_message_is_only_sent_for_positive_limits() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS input limit calls", (320, 200)).unwrap();
            EDIT_LIMIT_CALLS.with(|calls| calls.borrow_mut().clear());
            for (limit, expected) in [(3, "abc"), (0, "abcde"), (-1, "abcde")] {
                testing::answer_next_input(Some("abcde"));
                assert_eq!(
                    window
                        .input_dialog(555, "Prompt", "Caption", "old", limit)
                        .unwrap(),
                    Some(expected.into())
                );
            }
            EDIT_LIMIT_CALLS.with(|calls| assert_eq!(*calls.borrow(), [3]));
        });
    }

    #[test]
    fn c3_caption_buttons_and_drag_use_the_native_modal_handler() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS native caption", (320, 200)).unwrap();
            window.events.modal_defaults.set(Some(0));
            for part in [
                HTCAPTION,
                HTLEFT,
                HTBOTTOMRIGHT,
                HTCLOSE,
                HTMINBUTTON,
                HTMAXBUTTON,
            ] {
                let before = window.events.modal_defaults.get().unwrap();
                unsafe { SendMessageW(window.handle, WM_NCLBUTTONDOWN, part as usize, 0) };
                assert_eq!(
                    window.events.modal_defaults.get(),
                    Some(before + 1),
                    "{part}"
                );
            }
            for command in [SC_MOVE, SC_SIZE] {
                let before = window.events.modal_defaults.get().unwrap();
                unsafe { SendMessageW(window.handle, WM_SYSCOMMAND, command as usize, 0) };
                assert_eq!(
                    window.events.modal_defaults.get(),
                    Some(before + 1),
                    "{command}"
                );
            }
        });
    }

    #[test]
    fn the_screensaver_starts_unless_the_script_blocks_it() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS screensaver", (320, 200)).unwrap();
            window.events.modal_defaults.set(Some(0));
            for (allow, calls) in [(false, 0), (true, 1), (false, 1)] {
                window.allow_screensaver(allow);
                unsafe { SendMessageW(window.handle, WM_SYSCOMMAND, SC_SCREENSAVE as usize, 0) };
                assert_eq!(window.events.modal_defaults.get(), Some(calls), "{allow}");
            }
        });
    }

    #[test]
    fn c3_native_system_keys_and_caption_menu_use_default_handling() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS system keys", (320, 200)).unwrap();
            window.events.modal_defaults.set(Some(0));
            window.allow_screensaver(false);
            for (message, key) in [
                (WM_NCLBUTTONDOWN, HTSYSMENU as usize),
                (WM_NCRBUTTONDOWN, HTCAPTION as usize),
                (WM_NCRBUTTONUP, HTCAPTION as usize),
                (WM_NCRBUTTONDBLCLK, HTCAPTION as usize),
                (WM_CONTEXTMENU, 0),
                (WM_POPUPSYSTEMMENU, 0),
                (WM_SYSCOMMAND, SC_KEYMENU as usize),
                (WM_SYSCOMMAND, SC_MOUSEMENU as usize),
                (WM_SYSCOMMAND, SC_MONITORPOWER as usize),
                (WM_SYSKEYDOWN, 0x20),
                (WM_SYSKEYDOWN, usize::from(VK_F4)),
                (WM_SYSKEYUP, usize::from(VK_F10)),
                (WM_SYSCHAR, 0x20),
                (WM_KEYDOWN, usize::from(VK_F10)),
                (WM_KEYUP, usize::from(VK_F10)),
            ] {
                let before = window.events.modal_defaults.get().unwrap();
                unsafe { SendMessageW(window.handle, message, key, 1 << 29) };
                assert_eq!(
                    window.events.modal_defaults.get(),
                    Some(before + 1),
                    "{message:x}/{key:x}"
                );
            }
            assert!(!window.take_close());
            window.take_key();
            unsafe { SendMessageW(window.handle, WM_KEYDOWN, 0x41, 0) };
            for key in [usize::from(VK_F4), usize::from(VK_F10), 0x12] {
                let before = window.events.modal_defaults.get().unwrap();
                unsafe { SendMessageW(window.handle, WM_SYSKEYDOWN, key, 0) };
                let expected = before + u32::from(key == usize::from(VK_F4));
                assert_eq!(window.events.modal_defaults.get(), Some(expected));
            }
            assert_eq!(window.take_key(), Some(0x41));
        });
    }

    #[test]
    fn sound_signals_follow_activation_and_only_enabled_caption_moves() {
        testing::on_hidden_desktop(move || {
            let window = Window::open("Sound window signals", (320, 200)).unwrap();
            window.events.modal_defaults.set(Some(0));
            let active = window.sound_activity();
            let paused = window.sound_pause();
            unsafe {
                SendMessageW(window.handle, WM_ACTIVATE, WA_ACTIVE as usize, 0);
            }
            assert!(active.load(Ordering::Relaxed));
            unsafe {
                SendMessageW(window.handle, WM_ACTIVATEAPP, 0, 0);
            }
            assert!(
                active.load(Ordering::Relaxed),
                "WM_ACTIVATEAPP does not write the native active byte"
            );
            unsafe {
                SendMessageW(window.handle, WM_ACTIVATE, 0, 0);
            }
            assert!(!active.load(Ordering::Relaxed));
            for enabled in [false, true] {
                window.caption_sound_pause(enabled);
                unsafe {
                    SendMessageW(window.handle, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                }
                assert_eq!(paused.load(Ordering::Relaxed), enabled);
                for msg in [
                    WM_ENTERSIZEMOVE,
                    WM_SIZE,
                    WM_POWERBROADCAST,
                    WM_WTSSESSION_CHANGE,
                ] {
                    unsafe {
                        SendMessageW(window.handle, msg, 0, 0);
                    }
                    assert_eq!(paused.load(Ordering::Relaxed), enabled, "message {msg:x}");
                }
                unsafe {
                    SendMessageW(window.handle, WM_EXITSIZEMOVE, 0, 0);
                }
                assert!(!paused.load(Ordering::Relaxed));
                // Without a release the next frame forgets the press.
                unsafe {
                    SendMessageW(window.handle, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                }
                assert_eq!(paused.load(Ordering::Relaxed), enabled);
                window.take_caption_pause_ms(true);
                assert!(!paused.load(Ordering::Relaxed));
            }
            unsafe {
                SendMessageW(window.handle, WM_ACTIVATE, WA_CLICKACTIVE as usize, 0);
            }
            drop(window);
            assert!(!active.load(Ordering::Relaxed));
        });
    }

    #[test]
    fn caption_timer_only_tracks_caption_presses_and_finishes_once() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS caption timer", (320, 200)).unwrap();
            window.events.modal_defaults.set(Some(0));
            for end in [WM_NCLBUTTONUP, WM_LBUTTONUP, WM_EXITSIZEMOVE] {
                unsafe {
                    SendMessageW(window.handle, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                }
                assert!(window.events.caption_started.get().is_some());
                unsafe {
                    SendMessageW(window.handle, end, 0, 0);
                }
                assert!(window.events.caption_started.get().is_none());
                window.take_caption_pause_ms(true);
            }
            for part in [HTLEFT, HTBOTTOMRIGHT, HTCLOSE] {
                unsafe {
                    SendMessageW(window.handle, WM_NCLBUTTONDOWN, part as usize, 0);
                }
                assert!(window.events.caption_started.get().is_none());
            }
            window.events.caption_started.set(Some(0xffff_fff0));
            finish_caption(&window.events, 0x10);
            finish_caption(&window.events, 0x20);
            assert_eq!(window.take_caption_pause_ms(true), 32);
            assert_eq!(window.take_caption_pause_ms(true), 0);
            let pressed = unsafe { timeGetTime() }.wrapping_sub(5000);
            window.events.caption_started.set(Some(pressed));
            assert_eq!(window.take_caption_pause_ms(true), 0);
            assert_eq!(window.take_caption_pause_ms(false), 0);
            window.events.caption_started.set(Some(pressed));
            assert!((5000..8000).contains(&window.take_caption_pause_ms(false)));
            assert_eq!(window.take_caption_pause_ms(false), 0);
        });
    }

    #[test]
    fn sizing_uses_the_native_aspect_rounding_and_edge_table() {
        testing::on_hidden_desktop(move || {
            for (value, expected) in [
                (0.0, 0),
                (0.5, 1),
                (-1.5, -1),
                (-1.75, -1),
                (3.5, 4),
                (2_147_483_646.75, i32::MAX),
                (2_147_483_647.5, i32::MIN),
                (-2_147_483_649.0, i32::MIN),
                (f64::INFINITY, i32::MIN),
            ] {
                assert_eq!(rounded(value), expected, "{value}");
            }
            for (height, corners) in [
                (
                    80,
                    [
                        [-7, 0, 100, 80],
                        [0, 0, 107, 80],
                        [-7, 0, 100, 80],
                        [0, 0, 107, 80],
                    ],
                ),
                (
                    60,
                    [
                        [0, -15, 100, 60],
                        [0, -15, 100, 60],
                        [0, 0, 100, 75],
                        [0, 0, 100, 75],
                    ],
                ),
            ] {
                for (part, expected) in [
                    WMSZ_TOPLEFT,
                    WMSZ_TOPRIGHT,
                    WMSZ_BOTTOMLEFT,
                    WMSZ_BOTTOMRIGHT,
                ]
                .into_iter()
                .zip(corners)
                {
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: 100,
                        bottom: height,
                    };
                    constrain_sizing(part as usize, &mut rect, (4, 3), (0, 0));
                    assert_eq!(
                        [rect.left, rect.top, rect.right, rect.bottom],
                        expected,
                        "{part} {height}"
                    );
                }
            }
            for (part, expected) in [
                (WMSZ_LEFT, [0, 0, 104, 85]),
                (WMSZ_RIGHT, [0, 0, 104, 85]),
                (WMSZ_TOP, [0, 0, 111, 90]),
                (WMSZ_BOTTOM, [0, 0, 111, 90]),
                (99, [0, 0, 104, 90]),
            ] {
                let mut rect = RECT {
                    left: 0,
                    top: 0,
                    right: 104,
                    bottom: 90,
                };
                constrain_sizing(part as usize, &mut rect, (4, 3), (4, 10));
                assert_eq!(
                    [rect.left, rect.top, rect.right, rect.bottom],
                    expected,
                    "{part}"
                );
            }
        });
    }

    #[test]
    fn only_a_configured_main_window_constrains_native_sizing() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS native sizing", (320, 200)).unwrap();
            let original = RECT {
                left: 100,
                top: 100,
                right: 500,
                bottom: 400,
            };
            let mut rect = original;
            unsafe {
                SendMessageW(
                    window.handle,
                    WM_SIZING,
                    WMSZ_RIGHT as usize,
                    (&raw mut rect) as isize,
                )
            };
            assert!(same_rect(&rect, &original));
            window.set_resize_canvas(Some((800, 600)));
            unsafe {
                SendMessageW(
                    window.handle,
                    WM_SIZING,
                    WMSZ_RIGHT as usize,
                    (&raw mut rect) as isize,
                );
                let mut frame = RECT {
                    right: 320,
                    bottom: 240,
                    ..RECT::default()
                };
                assert_ne!(
                    AdjustWindowRectEx(
                        &mut frame,
                        GetWindowLongW(window.handle, GWL_STYLE) as u32,
                        0,
                        0
                    ),
                    0
                );
                let mut expected = original;
                constrain_sizing(
                    WMSZ_RIGHT as usize,
                    &mut expected,
                    (800, 600),
                    (
                        frame.right - frame.left - 320,
                        frame.bottom - frame.top - 240,
                    ),
                );
                assert!(same_rect(&rect, &expected));
            }
            assert!(!same_rect(&rect, &original));
        });
    }

    #[test]
    fn client_cursor_follows_visibility_and_keeps_the_selected_shape() {
        testing::on_hidden_desktop(|| {
            let window = Window::open("YU-RIS client cursor", (64, 48)).unwrap();
            for shape in [0, 1, 2] {
                window.set_cursor_shape(shape).unwrap();
                let expected = testing::cursor_handle(&window);
                assert_ne!(expected, 0);
                assert_eq!(testing::client_cursor(&window), expected);
                window.hide_cursor(true);
                assert_eq!(testing::client_cursor(&window), 0);
                window.hide_cursor(false);
                assert_eq!(testing::client_cursor(&window), expected);
            }
        });
    }

    #[test]
    fn custom_cursor_preserves_bitmap_channels_alpha_and_hotspot() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS custom cursor", (320, 200)).unwrap();
            let rgba = [17, 51, 209, 127, 31, 101, 229, 255];
            window.set_cursor_image((2, 1), (1, 0), &rgba).unwrap();
            let snapshot = testing::cursor_image(&window).unwrap();
            assert_eq!(snapshot.size, (2, 1));
            assert_eq!(snapshot.hotspot, (1, 0));
            assert_eq!(snapshot.rgba, rgba);
            for (size, bytes) in [
                ((0, 1), &rgba[..0]),
                ((1, 1), &rgba[..3]),
                ((i32::MAX as u32 + 1, 1), &rgba[..]),
            ] {
                assert!(window.set_cursor_image(size, (0, 0), bytes).is_err());
                assert_eq!(testing::cursor_image(&window).unwrap(), snapshot);
            }
            window
                .set_cursor_image((1, 1), (0, 0), &[41, 71, 139, 0])
                .unwrap();
            assert_eq!(
                testing::cursor_image(&window).unwrap().rgba,
                [41, 71, 139, 0]
            );
            for index in [0, 13, 14, usize::MAX] {
                window.set_cursor_shape(index).unwrap();
                let expected = if index == 13 { IDC_HELP } else { IDC_ARROW };
                assert_eq!(window.events.cursor.get(), unsafe {
                    LoadCursorW(null_mut(), expected)
                });
            }
        });
    }

    #[test]
    fn input_dialog_uses_the_native_edit_limit_default_and_result_capacity() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS input dialog", (320, 200)).unwrap();
            testing::answer_next_input(Some("abcde"));
            assert_eq!(
                window
                    .input_dialog(555, "Prompt", "Caption", "old", 3)
                    .unwrap(),
                Some("abc".into())
            );
            testing::answer_next_input(None);
            assert_eq!(
                window
                    .input_dialog(555, "Prompt", "Caption", "default", 3)
                    .unwrap(),
                Some("default".into())
            );
            // The code page of the system does not matter.
            testing::answer_next_input(Some("ひ𠮷"));
            let answer = window.input_dialog(555, "問", "題", "あ", 0);
            assert_eq!(answer.unwrap(), Some("ひ𠮷".into()));
            testing::answer_next_input(None);
            let answer = window.input_dialog(555, "問", "題", "あ é", 0);
            assert_eq!(answer.unwrap(), Some("あ é".into()));
            for limit in [0, -1] {
                testing::answer_next_input(None);
                assert_eq!(
                    window
                        .input_dialog(555, "Prompt", "Caption", &"x".repeat(4096), limit)
                        .unwrap(),
                    Some("x".repeat(4095))
                );
            }
            let bytes = |version| {
                input_template(version)
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>()
            };
            let modern = bytes(555);
            let legacy = bytes(290);
            assert_eq!(bytes(247), modern);
            assert_eq!(modern.len(), 156);
            assert_eq!(legacy.len(), 156);
            let differences: Vec<_> = modern
                .iter()
                .zip(&legacy)
                .enumerate()
                .filter_map(|(offset, (&left, &right))| {
                    (left != right).then_some((offset, left, right))
                })
                .collect();
            assert_eq!(
                differences,
                [
                    (22, 155, 162),
                    (68, 51, 56),
                    (108, 141, 148),
                    (140, 141, 148)
                ]
            );
            testing::answer_next_input(None);
            assert_eq!(
                window
                    .input_dialog(290, "Prompt", "Caption", "legacy", 0)
                    .unwrap(),
                Some("legacy".into())
            );
        });
    }

    #[test]
    fn window_alpha_clamps_only_the_upper_bound_before_byte_truncation() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS alpha", (320, 200)).unwrap();
            for (operand, alpha) in [(113, 113), (300, 255), (-2, 254), (-256, 0)] {
                window.set_alpha(operand).unwrap();
                let mut actual = 0;
                unsafe {
                    assert_ne!(
                        GetLayeredWindowAttributes(
                            window.handle,
                            null_mut(),
                            &mut actual,
                            null_mut()
                        ),
                        0
                    );
                }
                assert_eq!(actual, alpha, "{operand}");
            }
        });
    }

    #[test]
    fn flash_always_uses_the_taskbar_flag_and_keeps_both_unsigned_operands() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS flash", (320, 200)).unwrap();
            FLASH_CALLS.with(|calls| calls.borrow_mut().clear());
            window.flash(0, 0);
            window.flash(u32::MAX, 0x8000_0000);
            FLASH_CALLS.with(|calls| {
                assert_eq!(
                    *calls.borrow(),
                    [
                        (window.handle, FLASHW_TRAY, 0, 0),
                        (window.handle, FLASHW_TRAY, u32::MAX, 0x8000_0000)
                    ]
                )
            });
        });
    }

    #[test]
    fn region_uses_rgb_runs_ignores_alpha_and_excludes_the_last_row() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS region", (320, 200)).unwrap();
            let mut rgba = [0; 3 * 3 * 4];
            for pixel in [0, 2, 4, 6, 7, 8] {
                rgba[pixel * 4] = 17;
            }
            window.set_region_image((3, 3), &rgba).unwrap();
            unsafe {
                let region = CreateRectRgn(0, 0, 0, 0);
                assert!(!region.is_null());
                assert_ne!(GetWindowRgn(window.handle, region), 0);
                let inside: Vec<_> = (0..3)
                    .flat_map(|y| (0..3).map(move |x| PtInRegion(region, x, y) != 0))
                    .collect();
                assert_eq!(
                    inside,
                    [true, false, true, false, true, false, false, false, false]
                );
                DeleteObject(region);
            }
            assert_eq!(
                region_data((3, 1), &rgba[..12]).unwrap(),
                [32, 1, 0, 32, 0, 0, 3, 1]
            );
            let mut rgba = [0, 0, 0, 0, 17, 0, 0, 0].repeat(2000);
            rgba.resize(rgba.len() * 2, 0);
            assert!(region_data((4000, 2), &rgba).is_err());
            assert!(region_data((3, 3), &rgba[..3]).is_err());
        });
    }

    #[test]
    fn an_empty_menu_association_detaches_the_window_menu() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS menu association", (320, 200)).unwrap();
            unsafe {
                let menu = CreateMenu();
                assert!(!menu.is_null());
                assert_ne!(SetMenu(window.handle, menu), 0);
                window.clear_menu().unwrap();
                assert!(GetMenu(window.handle).is_null());
                DestroyMenu(menu);
            }
        });
    }

    #[test]
    fn client_buttons_remain_held_until_each_button_is_released() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS client buttons", (320, 200)).unwrap();
            let send = |msg| unsafe { SendMessageW(window.handle, msg, 0, packed(20, 20)) };
            send(WM_LBUTTONDOWN);
            send(WM_RBUTTONDOWN);
            assert_eq!(window.buttons(), 3);
            assert_eq!(window.take_button(), Some(2));
            send(WM_RBUTTONUP);
            assert_eq!(window.buttons(), 1);
            send(WM_LBUTTONUP);
            assert_eq!(window.buttons(), 0);
            send(WM_MOUSEMOVE);
            send(WM_MOUSEMOVE);
            assert!(window.take_move());
            assert!(!window.take_move());
        });
    }

    #[test]
    fn client_drag_uses_rgb_and_the_cached_logical_point_before_native_caption_handling() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
            let window = Window::open("YU-RIS client drag", (320, 200)).unwrap();
            window.events.modal_defaults.set(Some(0));
            let rgba = [17, 0, 0, 0, 0, 0, 0, 255, 0, 19, 0, 0, 0, 0, 23, 0];
            let mask = Rc::new(DragMask::new((2, 2), (0, 0), &rgba).unwrap());
            assert!(mask.contains((0, 0)));
            assert!(!mask.contains((1, 0)));
            assert!(!mask.contains((-1, 0)));
            window.set_drag_mask(Some(mask));
            for (point, count) in [((0, 0), 1), ((1, 0), 1), ((1, 1), 2)] {
                window.set_logical_cursor(point);
                unsafe {
                    SendMessageW(window.handle, WM_LBUTTONDOWN, 0, packed(250, 150));
                }
                let before = window.events.modal_defaults.get();
                window.start_client_drag();
                // The modal loop starts with the next messages, after the
                // script has seen this input round.
                assert_eq!(window.events.modal_defaults.get(), before);
                assert!(messages());
                assert_eq!(window.events.modal_defaults.get(), Some(count));
                window.start_client_drag();
                assert!(messages());
                assert_eq!(window.events.modal_defaults.get(), Some(count));
                unsafe {
                    SendMessageW(window.handle, WM_LBUTTONUP, 0, 0);
                }
            }
            // Windows sees neither message of a drag: nothing captures the
            // mouse. A double click is an ordinary one.
            window.set_logical_cursor((0, 0));
            let capture = || unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture() == window.handle
            };
            testing::press_left(&window);
            assert!(!capture());
            window.start_client_drag();
            assert!(messages());
            unsafe {
                SendMessageW(window.handle, WM_LBUTTONDBLCLK, 0, packed(250, 150));
            }
            assert!(capture());
            window.start_client_drag();
            assert!(messages());
            assert_eq!(window.events.modal_defaults.get(), Some(3));
            testing::release_left(&window);
            let mask = DragMask::new((2, 2), (1, 0), &rgba).unwrap();
            assert!(!mask.contains((0, 0)));
            assert!(mask.contains((1, 0)));
            assert!(!mask.contains((2, 0)));
            assert!(DragMask::new((2, 2), (0, 0), &rgba[..3]).is_err());
        });
    }

    #[test]
    fn pad_poll_preserves_native_thresholds_order_and_cached_failure_state() {
        testing::on_hidden_desktop(move || {
            let state = |x, y, buttons| JOYINFOEX {
                dwSize: 52,
                dwFlags: 0x83,
                dwXpos: x,
                dwYpos: y,
                dwButtons: buttons,
                ..JOYINFOEX::default()
            };
            let mut pads = Gamepads {
                states: vec![state(0x7fff, 0x7fff, 0), state(0x7fff, 0x7fff, 0x8000_0001)],
            };
            let mut seen = Vec::new();
            let keys = pads.poll_with(|id, info| {
                seen.push((id, info.dwSize, info.dwFlags));
                if id == 0 {
                    info.dwXpos = 0x7ffe;
                    info.dwYpos = 0x8000;
                    info.dwButtons = 2;
                    0
                } else {
                    167
                }
            });
            assert_eq!(seen, [(0, 52, 0x83), (1, 52, 0x83)]);
            let held: Vec<_> = keys
                .iter()
                .enumerate()
                .filter_map(|(key, &down)| down.then_some(key))
                .collect();
            assert_eq!(held, [1, 2, 5, 40, 71]);
            let keys = pads.poll_with(|_, info| {
                info.dwXpos = 0x8000;
                info.dwYpos = 0x7ffe;
                info.dwButtons = 0;
                0
            });
            let held: Vec<_> = keys
                .iter()
                .enumerate()
                .filter_map(|(key, &down)| down.then_some(key))
                .collect();
            assert_eq!(held, [0, 3, 36, 39]);
            let mut pads = Gamepads { states: Vec::new() };
            assert!(
                !pads
                    .poll_with(|_, _| panic!("no WinMM devices"))
                    .into_iter()
                    .any(|key| key)
            );
        });
    }

    // The lock screen and the UAC prompt deny the cursor in the same way.
    #[test]
    fn the_last_cursor_position_stands_in_while_another_desktop_has_the_input() {
        testing::on_hidden_desktop(move || {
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
        });
    }

    #[test]
    fn minimize_hides_only_when_asked_and_toggle_restores() {
        testing::on_hidden_desktop(move || {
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
        });
    }

    #[test]
    fn the_client_answers_its_own_erase_and_follows_its_size() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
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
        });
    }

    #[test]
    fn a_size_change_repaints_the_whole_client() {
        testing::on_hidden_desktop(move || {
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
        });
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
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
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
        });
    }

    #[test]
    fn real_wm_paint_presents_static_frames_without_filling_the_window_dc() {
        testing::on_hidden_desktop(move || {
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
        });
    }

    #[test]
    fn hidden_hwnd_reads_its_client_size_and_latches_close() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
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
        });
    }

    #[test]
    fn window_modes_latch_requests_and_control_the_native_button_action() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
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
        });
    }

    #[test]
    fn print_client_retains_pixels_when_composition_is_busy() {
        testing::on_hidden_desktop(move || {
            use_hidden_desktop();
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
        });
    }
}
