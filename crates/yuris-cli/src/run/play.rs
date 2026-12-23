use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use encoding_rs::SHIFT_JIS;
use yuris_core::vm::{
    INPUT_KEYS, InputFrame, Limits, MenuDefinitions, MovieBackend, MovieRect, Site, Time,
    VisualCommand, VisualResult,
};
use yuris_desktop::{
    DragMask, FrameClock, Gamepads, MenuBank, MenuItem, MovieWindow, Viewport, Window, keyboard,
    messages, messages_but_input, system_time,
};
use yuris_host::dimensions;

use super::render::add_font_substitute;
use super::render::graphics::{Graphics, command_id, decode_text, id, int, number, raw};
use super::{Assets, Output, execute};
use crate::Result;

#[cfg(test)]
mod caption_tests;
#[cfg(test)]
mod close_cursor_tests;
#[cfg(test)]
mod close_tests;
#[cfg(test)]
mod menu_bars_tests;
#[cfg(test)]
mod menu_events_tests;
#[cfg(test)]
mod scale_tests;
#[cfg(test)]
mod ymv_tests;

#[derive(Default)]
pub(super) struct Options {
    substitutes: BTreeMap<String, String>,
    pub(super) muted: bool,
    pub(super) save_engine: Option<PathBuf>,
}

pub(crate) fn play_game(game: &Path, args: &[OsString]) -> Result<()> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--mute") => options.muted = true,
            Some("--save-engine") => {
                options.save_engine = Some(PathBuf::from(
                    args.next()
                        .ok_or("--save-engine requires an executable in the game directory")?,
                ));
            }
            Some("--font-substitute") => add_font_substitute(
                &mut options.substitutes,
                args.next()
                    .ok_or("--font-substitute requires requested=installed")?,
            )?,
            _ => return Err(format!("unknown play option {arg:?}").into()),
        }
    }
    execute(
        game,
        Limits::default(),
        None,
        false,
        Output::Desktop(options),
    )
}

struct View {
    native: Window,
    secondary_size: Option<(u32, u32)>,
    root: String,
    caption: Vec<u8>,
    enabled: i8,
    alpha: i32,
    z: i64,
    close_mode: i64,
    max_mode: i64,
    min_mode: i64,
    menu_id: Vec<u8>,
}

impl View {
    fn open(caption: &[u8], size: (u32, u32), secondary: Option<usize>) -> io::Result<Self> {
        let native = Window::open(&decode_text(caption)?, size)?;
        native.set_resize_canvas(secondary.is_none().then_some(size));
        native.set_maximize_mode(secondary.is_none());
        Ok(Self {
            native,
            secondary_size: secondary.map(|_| size),
            root: secondary.map_or_else(String::new, |index| format!(":/w{index}/")),
            caption: caption.to_vec(),
            enabled: 1,
            alpha: 256,
            z: 0,
            close_mode: 1,
            max_mode: i64::from(secondary.is_none()),
            min_mode: 1,
            menu_id: Vec::new(),
        })
    }

    fn logical(&self, main_size: (i64, i64)) -> (u32, u32) {
        self.secondary_size
            .unwrap_or((main_size.0 as u32, main_size.1 as u32))
    }

    fn viewport(&self, logical: (u32, u32)) -> io::Result<Option<Viewport>> {
        let (width, height) = self.native.client_size()?;
        if width <= 0 || height <= 0 {
            return Ok(None);
        }
        if !self.native.fullscreen() && !self.native.maximized() {
            return Ok(Some(Viewport {
                x: 0,
                y: 0,
                width,
                height,
            }));
        }
        self.native.viewport(logical)
    }

    fn resize_client(&self, command: &VisualCommand<'_>, logical: (u32, u32)) -> io::Result<()> {
        let (x, y) = (int(command, b"WSX"), int(command, b"WSY"));
        if x.is_none() && y.is_none() {
            return Ok(());
        }
        let work = self.native.work_size()?;
        let (width, height) = (i64::from(logical.0), i64::from(logical.1));
        // WSY follows WSX in the engine. Submit the final dimensions in one move.
        if let Some(y) = y {
            let y = y.clamp(1, i64::from(work.1));
            self.native
                .resize_client(((width * y / height).max(1) as u32, y as u32))?;
        } else if let Some(x) = x {
            let x = x.clamp(1, i64::from(work.0));
            self.native
                .resize_client((x as u32, (height * x / width).max(1) as u32))?;
        }
        Ok(())
    }
}

fn bind_menu(
    bank: &mut MenuBank,
    definitions: &RefCell<MenuDefinitions>,
    window: &Window,
    id: &[u8],
) -> io::Result<()> {
    if id.first().is_none_or(|&byte| byte == 0) {
        return bank.bind(window, None, true);
    }
    let snapshot = definitions
        .borrow()
        .bar_snapshot(id)
        .map_err(|error| io::Error::other(format!("{error:?}")))?;
    bank.bind(
        window,
        Some(&menu_entries(snapshot.items)),
        snapshot.complete,
    )
}

fn menu_entries(items: Vec<yuris_core::vm::MenuItem>) -> Vec<MenuItem> {
    items
        .into_iter()
        .map(|item| MenuItem {
            name: item.name,
            enabled: item.enabled,
            checked: item.checked,
            code: item.code,
            children: item.children.map(menu_entries),
        })
        .collect()
}

/// What one input round reports to the cursor auto-hide interval.
#[derive(Clone, Copy, Default)]
struct PointerInput {
    /// The engine's any-key counter is positive.
    key: bool,
    /// The cursor is outside the main window's client area.
    outside: bool,
    moved: bool,
    clicked: bool,
    wheel: bool,
}

struct Pointer {
    mode: i64,
    timeout_ms: u32,
    respond_to_move: bool,
    respond_to_click: bool,
    respond_to_wheel: bool,
    idle_since: Option<u32>,
    hidden: bool,
    /// Before version 555, a round starts the idle interval only while the
    /// any-key slot is held, so the cursor hides after keyboard play.
    waits_for_key: bool,
}

impl Pointer {
    /// Every build starts with auto-hide on, a 2500 ms interval and a
    /// visible cursor.
    fn new(version: u32) -> Self {
        Self {
            mode: 1,
            timeout_ms: 2500,
            respond_to_move: true,
            respond_to_click: true,
            respond_to_wheel: true,
            idle_since: None,
            hidden: false,
            waits_for_key: version != 555,
        }
    }

    fn set_mode(&mut self, mode: i64) {
        match mode {
            0 | 2 => {
                self.idle_since = None;
                self.hidden = mode == 0;
            }
            1 => {
                if self.idle_since.is_none() {
                    self.hidden = false;
                }
            }
            _ => return,
        }
        self.mode = mode;
    }

    fn hidden(&mut self, now: i64, input: PointerInput) -> bool {
        if self.mode != 1 {
            return self.hidden;
        }
        let now = now as u32;
        if self.idle_since.is_none() && (input.key || !self.waits_for_key) {
            self.idle_since = Some(now);
        }
        // Expiry and activity count only while the interval runs
        // (Four-leaf 0x40579d).
        let Some(start) = self.idle_since else {
            return self.hidden;
        };
        if start.wrapping_add(self.timeout_ms) < now {
            self.hidden = true;
        }
        if input.outside
            || (self.respond_to_move && input.moved)
            || (self.respond_to_click && input.clicked)
            || (self.respond_to_wheel && input.wheel)
        {
            self.idle_since = None;
            self.hidden = false;
        }
        self.hidden
    }
}

pub(super) struct Play {
    movie_cancelled: bool,
    movies: [Option<MovieView>; 2],
    movie_game: (i32, i32),
    movie_layout: u8,
    movie_fullscreen: bool,
    pub(super) graphics: Graphics,
    pub(super) sound_window: super::sound::live::WindowState,
    views: [Option<View>; 4],
    application_caption: Vec<u8>,
    menu_command_slot: Rc<Cell<i64>>,
    /// Game windows report WM_COMMAND to the slot. 555 routes from the
    /// start; 247 and 290 once their VM supplies menu definitions.
    routes_menu_commands: bool,
    /// Whether routing includes system command 30001. Only the 555 window
    /// procedure answers it; 247 and 290 leave it to the default handler.
    routes_size_reset: bool,
    /// Present while the VM, not the host fallback, owns the MENU family.
    menu_definitions: Option<Rc<RefCell<MenuDefinitions>>>,
    menu_bank: MenuBank,
    popup_bank: MenuBank,
    popup_point: Option<(i32, i32)>,
    cursors: [(i64, i64, bool); 4],
    clock: FrameClock,
    start: Instant,
    paused: Duration,
    frames: u64,
    dirty: bool,
    closed: bool,
    close_requested: bool,
    run_in_background: bool,
    accept_keyboard: bool,
    /// The engine's any-key state at its last keyboard update.
    any_key: bool,
    accept_mouse: bool,
    mouse_input: u8,
    accept_pad: bool,
    gamepads: Gamepads,
    drag_id: Option<(String, i64)>,
    pointer: Pointer,
}

struct MovieView {
    window: MovieWindow,
    playback: yuris_host::movie::MoviePlayback,
    rect: MovieRect,
    initial_client: (i32, i32),
    initial_fit: bool,
}

impl Play {
    pub(super) fn new(
        options: Options,
        size: (i64, i64),
        caption: &[u8],
        visible: bool,
        version: u32,
    ) -> io::Result<Self> {
        let caption = if version == 555 {
            let caption = caption.split(|&byte| byte == 0).next().unwrap_or_default();
            if caption.len() > 128 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "application caption exceeds 128 bytes",
                ));
            }
            if caption.is_empty() { b" " } else { caption }
        } else if caption.is_empty() {
            b"YU-RIS"
        } else {
            caption
        };
        let mut graphics = Graphics::new(size, options.substitutes)?;
        graphics.fonts.read_ahead();
        let view = View::open(caption, dimensions(size.0, size.1)?, None)?;
        view.native.show(visible);
        let mut sound_window = super::sound::live::WindowState::new(view.native.sound_activity());
        sound_window.forced = view.native.sound_pause();
        let start = Instant::now();
        Ok(Self {
            movie_cancelled: false,
            movies: [None, None],
            movie_game: (size.0 as i32, size.1 as i32),
            movie_layout: 1,
            movie_fullscreen: true,
            sound_window,
            graphics,
            views: [Some(view), None, None, None],
            application_caption: caption.to_vec(),
            menu_command_slot: Rc::new(Cell::new(0)),
            routes_menu_commands: false,
            routes_size_reset: false,
            menu_definitions: None,
            menu_bank: MenuBank::default(),
            popup_bank: MenuBank::default(),
            popup_point: None,
            cursors: [(0, 0, false); 4],
            clock: FrameClock::new(start),
            start,
            paused: Duration::ZERO,
            frames: 0,
            dirty: true,
            closed: false,
            close_requested: false,
            run_in_background: true,
            accept_keyboard: true,
            any_key: false,
            accept_mouse: true,
            mouse_input: 1,
            accept_pad: false,
            gamepads: Gamepads::new(),
            drag_id: None,
            pointer: Pointer::new(version),
        })
    }

    pub(super) fn script_version(&mut self, version: u32) {
        self.graphics.script_version(version);
        if version == 555 {
            self.routes_size_reset = true;
            self.route_menu_commands();
            for view in self.views.iter().flatten() {
                view.native.set_close_mode(view.close_mode as u8);
            }
            if let Some(main) = &self.views[0] {
                main.native.enable_size_reset_menu();
            }
        }
    }

    pub(super) fn menu_command_slot(&self) -> Rc<Cell<i64>> {
        self.menu_command_slot.clone()
    }

    pub(super) fn menu_definitions(&mut self, definitions: Rc<RefCell<MenuDefinitions>>) {
        self.menu_definitions = Some(definitions);
        self.route_menu_commands();
    }

    fn route_menu_commands(&mut self) {
        self.routes_menu_commands = true;
        for view in self.views.iter().flatten() {
            view.native
                .route_menu_commands(self.menu_command_slot.clone(), self.routes_size_reset);
        }
    }

    pub(super) fn menu_popup(&mut self, menu: yuris_core::vm::MenuSnapshot) -> io::Result<()> {
        // Unlike a menu-bar rebuild, a partial popup remains eligible to open.
        self.popup_bank.prepare_popup(menu_entries(menu.items))?;
        self.popup_point = Some(
            self.views[0]
                .as_ref()
                .ok_or_else(|| io::Error::other("main WINDOW missing"))?
                .native
                .popup_point()?,
        );
        Ok(())
    }

    fn finish_menu(&mut self) -> io::Result<()> {
        let Some(point) = self.popup_point else {
            return Ok(());
        };
        let main = &self.views[0]
            .as_ref()
            .ok_or_else(|| io::Error::other("main WINDOW missing"))?
            .native;
        let command = self.popup_bank.track_popup(main, point);
        self.popup_point = None;
        if main.destroyed() {
            return Ok(());
        }
        main.post_menu_command(command)
    }

    pub(super) fn invalidate(&mut self) {
        self.dirty = true;
    }

    pub(super) fn movie_settings(&mut self, settings: Option<&[u8]>) {
        self.movie_layout = super::movie::layout::setting(settings);
        if self.graphics.version == 555
            && let Some(view) = &self.views[0]
        {
            view.native.set_scale_mode(self.movie_layout);
        }
    }
    pub(super) fn movie_window_state(&mut self, method: u8, play: bool, mci_active: bool) {
        let (fullscreen, resize) =
            super::movie::layout::window_gates(self.graphics.version, method, play, mci_active);
        self.movie_fullscreen = fullscreen;
        if let Some(view) = &self.views[0] {
            view.native.set_movie_resize_lock(!resize);
        }
    }
    fn movie_layout(
        &self,
        index: usize,
        rect: MovieRect,
        initial: bool,
    ) -> io::Result<super::movie::layout::Layout> {
        let view = self.views[0]
            .as_ref()
            .ok_or_else(|| io::Error::other("main WINDOW missing"))?;
        let client = view.native.client_size()?;
        let fit = view.native.fullscreen() || view.native.maximized();
        Ok(super::movie::layout::Layout {
            version: self.graphics.version,
            backend: if index == 0 {
                MovieBackend::DirectShow
            } else {
                MovieBackend::Mci
            },
            rect,
            game: self.movie_game,
            logical: view.logical(self.graphics.size),
            setting: self.movie_layout,
            initial_client: if initial {
                client
            } else {
                self.movies[index]
                    .as_ref()
                    .map_or(client, |m| m.initial_client)
            },
            initial_fit: if initial {
                fit
            } else {
                self.movies[index].as_ref().map_or(fit, |m| m.initial_fit)
            },
        })
    }
    pub(super) fn movie_target(
        &self,
        index: usize,
        rect: MovieRect,
        initial: bool,
    ) -> io::Result<(u32, u32)> {
        let view = self.views[0].as_ref().unwrap();
        let rect = self.movie_layout(index, rect, initial)?.rect(
            view.native.client_size()?,
            view.native.fullscreen() || view.native.maximized(),
        );
        Ok((rect.width.max(1) as u32, rect.height.max(1) as u32))
    }
    pub(super) fn movies(
        &mut self,
        movies: [Option<(yuris_host::movie::MoviePlayback, MovieRect)>; 2],
    ) -> io::Result<()> {
        for (index, movie) in movies.into_iter().enumerate() {
            match movie {
                None => self.movies[index] = None,
                Some((playback, rect)) => {
                    let layout = self.movie_layout(
                        index,
                        rect,
                        self.movies[index]
                            .as_ref()
                            .is_none_or(|m| m.playback.retired()),
                    )?;
                    if let Some(view) = &mut self.movies[index] {
                        view.window.configure(playback.clone(), move |client, fit| {
                            let r = layout.rect(client, fit);
                            (r.x, r.y, r.width, r.height)
                        });
                        view.playback = playback;
                        view.rect = rect;
                        view.initial_client = layout.initial_client;
                        view.initial_fit = layout.initial_fit;
                    } else if let Some(parent) = &self.views[0] {
                        let window = MovieWindow::open(&parent.native)?;
                        window.configure(playback.clone(), move |client, fit| {
                            let r = layout.rect(client, fit);
                            (r.x, r.y, r.width, r.height)
                        });
                        self.movies[index] = Some(MovieView {
                            window,
                            playback,
                            rect,
                            initial_client: layout.initial_client,
                            initial_fit: layout.initial_fit,
                        });
                    }
                }
            }
        }
        self.present_movies()
    }
    pub(super) fn present_movies(&mut self) -> io::Result<()> {
        for movie in self.movies.iter().flatten() {
            if movie.playback.retired() {
                movie.window.hide();
                continue;
            }
            movie.window.update()?;
        }
        Ok(())
    }
    /// Opening blocks the script, not the window. Keys and buttons stay in the
    /// system queue, so afterwards they arrive as if nothing had waited.
    pub(super) fn movie_wait(&mut self) -> io::Result<bool> {
        let running = messages_but_input();
        self.collect_close_events();
        if !running
            || self.closed
            || self
                .views
                .iter()
                .flatten()
                .any(|view| view.close_mode == 2 && view.native.close_pending())
        {
            self.closed = true;
            self.movie_cancelled = true;
            return Ok(false);
        }
        self.present_movies()?;
        Ok(true)
    }
    /// Closing the window ended the wait for a movie. What the script makes of
    /// the missing movie is not an error of the game.
    pub(super) fn movie_cancelled(&self) -> bool {
        self.movie_cancelled
    }

    /// The first game window, until it has received WM_DESTROY.
    pub(super) fn main_window(&self) -> Option<&Window> {
        self.views[0]
            .as_ref()
            .map(|view| &view.native)
            .filter(|window| !window.destroyed())
    }

    pub(super) fn native_text_frame(
        &mut self,
        clock_ms: i64,
        clicked: bool,
        skip: bool,
    ) -> io::Result<u8> {
        let pending = self.graphics.text_window.pending();
        let result = self.graphics.native_text_frame(clock_ms, clicked, skip)?;
        self.dirty |= pending;
        Ok(result)
    }

    pub(super) fn take_caption_pause_ms(&self) -> u32 {
        self.views.iter().flatten().fold(0u32, |elapsed, view| {
            elapsed.wrapping_add(view.native.take_caption_pause_ms(self.run_in_background))
        })
    }

    pub(super) fn caption_pause_enabled(&self, enabled: bool) {
        if let Some(view) = &self.views[0] {
            view.native.caption_sound_pause(enabled);
        }
    }

    pub(super) fn poll(&mut self) -> io::Result<Option<Time>> {
        self.pump()?;
        if !self.run_in_background && !self.active() && !self.close_requested && !self.closed {
            let paused_at = Instant::now();
            let failed = self.sound_window.failed.clone();
            while !self.active()
                && !self.close_requested
                && !self.closed
                && !failed.load(std::sync::atomic::Ordering::Acquire)
            {
                std::thread::sleep(Duration::from_millis(16));
                self.pump()?;
            }
            self.paused += paused_at.elapsed();
            self.clock.rebase(Instant::now());
        }
        let elapsed = self.start.elapsed();
        Ok((!self.closed).then(|| Time {
            elapsed_ms: milliseconds(elapsed),
            game_ms: milliseconds(elapsed.saturating_sub(self.paused)),
            system_ms: system_time(),
        }))
    }

    /// The main window alone decides (555 `0x45c607`, 481 `0x45bc6b`), as it
    /// does for sound, even while another one has the focus.
    fn active(&self) -> bool {
        self.views[0]
            .as_ref()
            .is_some_and(|view| view.native.active())
    }

    fn pump(&mut self) -> io::Result<()> {
        if !messages() {
            self.closed = true;
        }
        self.collect_close_events();
        let modern = self.graphics.version == 555;
        if !modern {
            self.present_movies()?;
        }
        for (index, slot) in self.views.iter_mut().enumerate() {
            let Some(view) = slot.as_ref() else { continue };
            if view.native.destroyed() {
                continue;
            }
            if self.closed || !view.native.take_close() {
                continue;
            }
            match view.close_mode {
                0 => self.close_requested = true,
                1 => {
                    if modern && self.pointer.hidden {
                        self.pointer.idle_since = None;
                        self.pointer.hidden = false;
                    }
                    let (text, flags) = if modern {
                        ("終了します。よろしいですか？", 0x44)
                    } else {
                        ("アプリケーションを終了しますか？", 4)
                    };
                    let caption = if modern {
                        decode_text(&self.application_caption)?
                    } else {
                        "終了確認".into()
                    };
                    let answer = view.native.dialog(text, &caption, flags);
                    if modern && !messages() {
                        self.closed = true;
                    }
                    let close = if modern { answer != 7 } else { answer == 6 };
                    if close {
                        if modern {
                            view.native.destroy();
                            messages();
                        }
                        self.closed = true;
                    }
                }
                2 => self.closed = true,
                3 if index != 0 => *slot = None,
                _ => return Err(io::Error::other("invalid WINDOW CLOSEMODE")),
            }
        }
        self.collect_close_events();
        if modern && !self.closed {
            self.present_movies()?;
        }
        Ok(())
    }

    fn collect_close_events(&mut self) {
        if self.graphics.version != 555 {
            return;
        }
        for (index, slot) in self.views.iter_mut().enumerate() {
            let Some(view) = slot.as_ref() else {
                continue;
            };
            self.close_requested |= view.native.take_close_request();
            self.closed |= view.native.exit_requested();
            if index != 0 && view.native.destroyed() {
                *slot = None;
            }
        }
    }

    pub(super) fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
        if self.closed {
            return Ok(None);
        }
        if self.dirty && self.drag_id.is_some() {
            self.refresh_drag_mask()?;
        }
        let redraw = self.dirty && !self.clock.skips_frame();
        let mut frames = Vec::new();
        if redraw {
            let canvas = self.graphics.size;
            let logical_size = |view: &View| {
                let logical = view.logical(canvas);
                (i64::from(logical.0), i64::from(logical.1))
            };
            // The main window at its own size shows the kept window bitmap.
            let kept = self.views[0].as_ref().is_some_and(|view| {
                view.native.visible()
                    && view.root.is_empty()
                    && logical_size(view) == self.graphics.size
            });
            if kept {
                self.graphics.present("the main window")?;
            }
            for (index, view) in self
                .views
                .iter()
                .enumerate()
                .filter_map(|(index, view)| Some((index, view.as_ref()?)))
                .filter(|(_, view)| view.native.visible())
            {
                let logical = view.logical(self.graphics.size);
                let frame = if index == 0 && kept {
                    self.graphics.shown()?
                } else {
                    Cow::Owned(self.graphics.scene.frame(
                        &view.root,
                        logical_size(view),
                        [0, 0, 0, 255],
                    )?)
                };
                frames.push((index, logical, frame));
            }
        }
        let now = Instant::now();
        // A late frame has no time left. Sleeping for zero would still give the
        // rest of the time slice to any waiting thread, even one of a lower
        // priority, and make the next frame late as well.
        let rest = self.clock.next(now).saturating_duration_since(now);
        if !rest.is_zero() {
            std::thread::sleep(rest);
        }
        for (index, logical, frame) in frames {
            if let Some(view) = &self.views[index] {
                view.native.present(logical, frame.as_raw())?;
            }
        }
        if redraw {
            self.dirty = false;
        }
        self.finish_menu()?;
        let Some(time) = self.poll()? else {
            return Ok(None);
        };
        let mut keys = [false; INPUT_KEYS];
        let mut key_pressed = None;
        let mut mouse_pressed = None;
        let mut maximize_requested = None;
        let mut minimize_requested = None;
        let mut moved = false;
        let mut input_cursors = [(0, 0, false); 4];
        let main_port = self.views[0]
            .as_ref()
            .map(|view| view.viewport(view.logical(self.graphics.size)))
            .transpose()?
            .flatten();
        for (index, slot) in self.views.iter().enumerate() {
            let Some(view) = slot.as_ref() else {
                self.cursors[index] = (0, 0, false);
                continue;
            };
            let point = view.native.mouse_position()?;
            let logical = view.logical(self.graphics.size);
            let ((x, y), inside) = if index == 0 {
                main_port.map_or(((0, 0), false), |viewport| viewport.point(point, logical))
            } else {
                (
                    (i64::from(point.0), i64::from(point.1)),
                    (0..logical.0 as i32).contains(&point.0)
                        && (0..logical.1 as i32).contains(&point.1),
                )
            };
            let cursor = (
                x,
                y,
                inside && view.native.visible() && !view.native.minimized(),
            );
            view.native.set_logical_cursor((x, y));
            self.cursors[index] = cursor;
            let client_inside =
                main_port.is_some_and(|viewport| viewport.contains_client((x, y), logical));
            input_cursors[index] = (
                x,
                y,
                client_inside && view.native.visible() && !view.native.minimized(),
            );
            let wheel = view.native.take_wheel();
            let native_move = view.native.take_move();
            let last_key = view.native.take_key();
            let last_button = view.native.take_button();
            let window = index as u8 + 1;
            if view.native.take_maximize() {
                maximize_requested = Some(window);
            }
            if let Some(blocked) = view.native.take_minimize() {
                if self.graphics.version != 500 {
                    minimize_requested = Some(window);
                } else if blocked {
                    minimize_requested = Some(1);
                }
            }
            if view.native.active() {
                let state = keyboard()?;
                if self.accept_keyboard {
                    keys[8..256].copy_from_slice(&state[8..]);
                    key_pressed = key_pressed.or(last_key);
                }
                if self.accept_mouse {
                    moved = native_move;
                    let held = view.native.buttons();
                    for button in [1usize, 2, 4] {
                        keys[button] =
                            (client_inside && state[button]) || (held & button as u8) != 0;
                    }
                    keys[5] = wheel > 0;
                    keys[6] = wheel < 0;
                    keys[7] = native_move;
                    mouse_pressed = mouse_pressed.or(last_button.filter(|_| inside));
                }
            }
        }
        // Only 481 and 555 import joyGetPosEx.
        if self.accept_pad && matches!(self.graphics.version, 481 | 555) {
            let pad = self.gamepads.poll();
            keys[0x180..0x180 + pad.len()].copy_from_slice(&pad);
        }
        for view in self.views.iter().flatten() {
            view.native.start_client_drag();
        }
        // INPUT KEY=0 skips the engine's keyboard update, so the any-key
        // counter keeps its last value (Four-leaf 0x405704, Eroge 0x4069d4).
        if self.accept_keyboard {
            self.any_key = yuris_core::vm::any_key(&keys);
        }
        let hide = self.pointer.hidden(
            time.system_ms,
            PointerInput {
                key: self.any_key,
                outside: !input_cursors[0].2,
                moved,
                clicked: keys[1] || keys[2] || keys[4],
                wheel: keys[5] || keys[6],
            },
        );
        for view in self.views.iter().flatten() {
            view.native.hide_cursor(hide);
        }
        self.frames += 1;
        let work = self.views[0]
            .as_ref()
            .ok_or_else(|| io::Error::other("main WINDOW missing"))?
            .native
            .work_size()?;
        Ok(Some(InputFrame {
            time,
            display_size: (i64::from(work.0), i64::from(work.1)),
            cursors: input_cursors,
            keys,
            key_pressed,
            mouse_pressed,
            close_requested: std::mem::take(&mut self.close_requested),
            maximize_requested,
            minimize_requested,
        }))
    }

    pub(super) fn visual(
        &mut self,
        site: Site,
        command: &VisualCommand<'_>,
        assets: &mut Assets,
    ) -> io::Result<()> {
        match command.name {
            b"WINDOW" => self.window(site, command),
            b"WINDOWEND" => {
                if window_index(command)? == 0 {
                    return Err(io::Error::other("WINDOWEND cannot hide the main window"));
                }
                if let Some(view) = &self.views[window_index(command)?] {
                    view.native.show(false);
                }
                Ok(())
            }
            b"INPUT" => {
                self.accept_keyboard = byte_flag(command, b"KEY").unwrap_or(self.accept_keyboard);
                if let Some(value) = int(command, b"MOUSE") {
                    if self.mouse_input == 1 && value == 0 {
                        self.pointer.hidden = true;
                    }
                    if self.mouse_input == 0 && value == 1 {
                        self.pointer.hidden = false;
                    }
                    self.mouse_input = value as u8;
                    self.accept_mouse = self.mouse_input != 0;
                }
                self.accept_pad = byte_flag(command, b"PAD").unwrap_or(self.accept_pad);
                self.graphics
                    .unused(site, command, &[b"KEY", b"MOUSE", b"PAD"]);
                Ok(())
            }
            b"MOUSE" => self.mouse(site, command),
            b"FPS" => {
                if let Some(rate) = int(command, b"SET") {
                    self.clock.set_rate(rate as i32)?;
                }
                if let Some(skip) = int(command, b"SKIP") {
                    self.clock.set_skip(skip as u32);
                }
                self.graphics.unused(site, command, &[b"SET", b"SKIP"]);
                Ok(())
            }
            b"SYSTEM" => {
                self.set_canvas(0, int(command, b"SX"), int(command, b"SY"))?;
                if self.views[0]
                    .as_ref()
                    .is_some_and(|view| view.native.active())
                {
                    self.run_in_background =
                        byte_flag(command, b"BACKGROUNDEXEC").unwrap_or(self.run_in_background);
                    self.sound_window
                        .background
                        .store(self.run_in_background, std::sync::atomic::Ordering::Relaxed);
                }
                if let Some(allow) = flag(command, b"SCREENSAVER") {
                    for view in self.views.iter().flatten() {
                        view.native.allow_screensaver(allow);
                    }
                }
                self.graphics.unused(
                    site,
                    command,
                    &[
                        b"SX",
                        b"SY",
                        b"BACKGROUNDEXEC",
                        b"SCREENSAVER",
                        b"TIMECOUNT2",
                        b"TIMECOUNT3",
                        b"TIMECOUNT4",
                    ],
                );
                Ok(())
            }
            _ => {
                self.dirty |= matches!(command.name, b"CG" | b"CGACT" | b"CGEND");
                self.graphics.command(site, command, assets)
            }
        }
    }

    fn mouse(&mut self, site: Site, command: &VisualCommand<'_>) -> io::Result<()> {
        if let Some(mode) = int(command, b"MODE") {
            self.pointer.set_mode(mode);
        }
        if let Some(timeout) = int(command, b"TIME") {
            self.pointer.timeout_ms = timeout as u32;
        }
        if let Some(enabled) = byte_flag(command, b"MOVE") {
            self.pointer.respond_to_move = enabled;
        }
        if let Some(enabled) = byte_flag(command, b"CLICK") {
            self.pointer.respond_to_click = enabled;
        }
        if let Some(enabled) = byte_flag(command, b"WHEEL") {
            self.pointer.respond_to_wheel = enabled;
        }
        if let Some(shape) = int(command, b"CURSOR")
            && let Some(view) = &self.views[0]
        {
            view.native.set_cursor_shape(shape as u32 as usize)?;
        }
        if int(command, b"X").is_some() || int(command, b"Y").is_some() {
            let view = self.views[0]
                .as_ref()
                .ok_or_else(|| io::Error::other("MOUSE requires a main window"))?;
            let logical = view.logical(self.graphics.size);
            if let Some(port) = view.viewport(logical)? {
                let current = view.native.mouse_position()?;
                let target = port.client_point(
                    (
                        int(command, b"X").unwrap_or(0),
                        int(command, b"Y").unwrap_or(0),
                    ),
                    logical,
                    self.graphics.version,
                );
                view.native.set_mouse_position((
                    if int(command, b"X").is_some() {
                        target.0
                    } else {
                        current.0
                    },
                    if int(command, b"Y").is_some() {
                        target.1
                    } else {
                        current.1
                    },
                ))?;
            }
        }
        if let Some(name) = raw(command, b"ID") {
            let name = id(name)?;
            let (name, number) = self.graphics.layer_key(&name, None);
            if let Some(bitmap) = self
                .graphics
                .scene
                .get(&name, number.unwrap_or_default())
                .and_then(|layer| layer.bitmap.as_ref())
            {
                let mut bitmap = bitmap.clone();
                let pixels = bitmap.pixels_mut()?;
                let hotspot = (
                    int(command, b"HX").unwrap_or(0) as u16,
                    int(command, b"HY").unwrap_or(0) as u16,
                );
                if let Some(view) = &self.views[0] {
                    let size = pixels.dimensions();
                    let set = view.native.set_cursor_image(size, hotspot, pixels.as_raw());
                    warn("MOUSE ID", set);
                }
            }
        }
        self.graphics.unused(
            site,
            command,
            &[
                b"MODE", b"TIME", b"CLICK", b"WHEEL", b"MOVE", b"CURSOR", b"X", b"Y", b"HX", b"HY",
                b"ID",
            ],
        );
        Ok(())
    }

    fn set_canvas(
        &mut self,
        index: usize,
        width: Option<i64>,
        height: Option<i64>,
    ) -> io::Result<()> {
        let view = self.views[index]
            .as_mut()
            .ok_or_else(|| io::Error::other("WINDOW does not exist"))?;
        let old = view.logical(self.graphics.size);
        let next = (
            width.unwrap_or(i64::from(old.0)),
            height.unwrap_or(i64::from(old.1)),
        );
        let logical = dimensions(next.0, next.1)?;
        self.dirty |= old != logical;
        if index == 0 {
            self.graphics.size = next;
            view.native.set_resize_canvas(Some(logical));
        } else {
            view.secondary_size = Some(logical);
        }
        if index == 0 && old != logical {
            self.movies(std::array::from_fn(|index| {
                self.movies[index]
                    .as_ref()
                    .map(|m| (m.playback.clone(), m.rect))
            }))?;
        }
        Ok(())
    }

    fn refresh_drag_mask(&self) -> io::Result<()> {
        let mask = self
            .drag_id
            .as_ref()
            .and_then(|(name, number)| {
                self.graphics.scene.get(name, *number).and_then(|layer| {
                    layer
                        .bitmap
                        .clone()
                        .map(|bitmap| (name, layer.position, bitmap))
                })
            })
            .map(|(name, position, mut bitmap)| {
                let mut origin = (position.0 as i32, position.1 as i32);
                for (index, byte) in name.bytes().enumerate() {
                    if byte == b'/'
                        && index + 1 < name.len()
                        && let Some(parent) = self.graphics.scene.get(&name[..=index], 0)
                    {
                        origin.0 = origin.0.wrapping_add(parent.position.0 as i32);
                        origin.1 = origin.1.wrapping_add(parent.position.1 as i32);
                    }
                }
                let pixels = bitmap.pixels_mut()?;
                DragMask::new(pixels.dimensions(), origin, pixels.as_raw()).map(Rc::new)
            })
            .transpose()?;
        for view in self.views.iter().flatten() {
            view.native.set_drag_mask(mask.clone());
        }
        Ok(())
    }

    fn window(&mut self, site: Site, command: &VisualCommand<'_>) -> io::Result<()> {
        let index = window_index(command)?;
        let main_fullscreen = self.views[0]
            .as_ref()
            .is_some_and(|view| view.native.fullscreen());
        let caption = raw(command, b"CAPTION")
            .map(|bytes| bytes.split(|&byte| byte == 0).next().unwrap_or_default());
        if self.views[index].is_none() {
            let caption = caption
                .ok_or_else(|| io::Error::other("opening a secondary WINDOW needs CAPTION"))?;
            let logical = dimensions(
                int(command, b"SX").unwrap_or(128),
                int(command, b"SY").unwrap_or(128),
            )?;
            self.views[index] = Some(View::open(caption, logical, Some(index))?);
            self.dirty = true;
        }
        self.set_canvas(index, int(command, b"SX"), int(command, b"SY"))?;
        let (before, selected) = self.views.split_at_mut(index);
        let view = selected[0]
            .as_mut()
            .ok_or_else(|| io::Error::other("WINDOW does not exist"))?;
        if self.routes_menu_commands {
            view.native
                .route_menu_commands(self.menu_command_slot.clone(), self.routes_size_reset);
        }
        let main = before
            .first()
            .and_then(Option::as_ref)
            .map(|view| &view.native);
        let was_visible = view.native.visible();
        let empty_menu =
            raw(command, b"MENUID").is_none_or(|menu| menu.first().copied().unwrap_or(0) == 0);

        if let Some(caption) = caption.filter(|&caption| caption != view.caption) {
            view.native.set_caption(&decode_text(caption)?)?;
            view.caption = caption.to_vec();
        }
        if let Some(alpha) = int(command, b"A") {
            let alpha = alpha as i32;
            view.native.set_alpha(alpha)?;
            view.alpha = alpha;
        }
        if let Some(root) = raw(command, b"CGID") {
            let mut root = id(root)?;
            if !root.is_empty() && !root.ends_with('/') {
                root.push('/');
            }
            self.dirty |= view.root != root;
            view.root = root;
        }
        view.resize_client(command, view.logical(self.graphics.size))?;
        if let Some((width, height)) = view.secondary_size {
            let canvas = (i64::from(width), i64::from(height));
            self.graphics.secondary.insert(view.root.clone(), canvas);
        }
        if int(command, b"X").is_some() || int(command, b"Y").is_some() {
            let (x, y) = view.native.position()?;
            view.native
                .move_to((coordinate(command, b"X", x), coordinate(command, b"Y", y)))?;
        }
        if let Some(order) = int(command, b"Z").filter(|&order| order != view.z) {
            view.native.set_order(order, main)?;
            view.z = order;
        }
        if let Some(mode) = int(command, b"CLOSEMODE") {
            let mode = if self.graphics.version == 555 {
                i64::from(mode as u32)
            } else {
                mode
            };
            if !(0..=3).contains(&mode) || (mode == 3 && index == 0) {
                return Err(io::Error::other("invalid WINDOW CLOSEMODE for this window"));
            }
            view.close_mode = mode;
        }
        if self.graphics.version == 555 {
            view.native.set_close_mode(view.close_mode as u8);
        }
        if let Some(mode) = int(command, b"MAXMODE") {
            view.max_mode = i64::from(mode as i8);
            view.native.set_maximize_mode(view.max_mode != 0);
        }
        if let Some(mode) = int(command, b"MINMODE") {
            view.min_mode = i64::from(mode as i8);
            view.native.set_minimize_mode(view.min_mode != 0);
        }
        if let Some(enabled) = flag(command, b"RESIZE") {
            view.native.set_resizable(enabled)?;
        }
        if let Some(name) = raw(command, b"REGIONID") {
            let name = id(name)?;
            let (name, number) = self.graphics.layer_key(&name, None);
            let mut bitmap = self
                .graphics
                .scene
                .get(&name, number.unwrap_or_default())
                .and_then(|layer| layer.bitmap.clone())
                .ok_or_else(|| io::Error::other("WINDOW REGIONID requires a CG bitmap"))?;
            let pixels = bitmap.pixels_mut()?;
            let target = if index == 0 {
                &view.native
            } else {
                main.ok_or_else(|| io::Error::other("missing main window"))?
            };
            let set = target.set_region_image(pixels.dimensions(), pixels.as_raw());
            warn("WINDOW REGIONID", set);
        }
        if let Some(menu_id) = raw(command, b"MENUID") {
            if let Some(definitions) = &self.menu_definitions {
                view.menu_id = menu_id.to_vec();
                bind_menu(
                    &mut self.menu_bank,
                    definitions,
                    if main_fullscreen {
                        main.unwrap_or(&view.native)
                    } else {
                        &view.native
                    },
                    &view.menu_id,
                )?;
            } else if empty_menu {
                view.native.clear_menu()?;
            }
        }
        if let Some(name) = raw(command, b"DRAGID") {
            let name = id(name)?;
            let (name, number) = self.graphics.layer_key(&name, None);
            if self
                .graphics
                .scene
                .get(&name, number.unwrap_or_default())
                .is_none()
            {
                return Err(io::Error::other("WINDOW DRAGID requires a CG"));
            }
            self.drag_id = Some((name.to_string(), number.unwrap_or_default()));
        }
        if let Some(enabled) = int(command, b"FULLSCREENBUTTON").filter(|_| !main_fullscreen) {
            view.native.set_maximize_button(enabled == 1)?;
        }
        if let Some(count) = int(command, b"FLASH") {
            view.native
                .flash(count as u32, int(command, b"FLASHTIME").unwrap_or(0) as u32);
        }
        if let Some(enabled) =
            int(command, b"FULLSCREEN").filter(|_| index == 0 && self.movie_fullscreen)
        {
            if !(0..=1).contains(&enabled) {
                return Err(io::Error::other("WINDOW FULLSCREEN must be 0 or 1"));
            }
            let changed = view.native.fullscreen() != (enabled == 1);
            let definitions = self.menu_definitions.as_ref().filter(|_| changed);
            if definitions.is_some() {
                view.native.clear_menu()?;
            }
            view.native.set_fullscreen(enabled == 1)?;
            if let Some(definitions) = definitions {
                bind_menu(
                    &mut self.menu_bank,
                    definitions,
                    &view.native,
                    &view.menu_id,
                )?;
            }
        }
        if command.operand(b"MAXIMIZE").is_some() && !view.native.fullscreen() {
            view.native.toggle_maximize()?;
        }
        if let Some(mode) = int(command, b"MINIMIZE") {
            match (self.graphics.version, mode) {
                (_, 0) => view.native.minimize(false, false),
                (481, 1..) => view.native.minimize(true, mode != 2),
                (555, 1..=2) => view.native.minimize(true, mode == 2),
                (481 | 555, _) => {}
                _ => view.native.minimize(true, false),
            }
        }
        if let Some(enabled) = int(command, b"E") {
            view.enabled = enabled as i8;
            view.native.show(view.enabled > 0);
        } else if caption.is_some() && view.enabled > 0 && !view.native.visible() {
            view.native.show(true);
        }
        if int(command, b"ACTIVE") == Some(1) {
            view.native.activate();
        }
        self.dirty |= !was_visible && view.native.visible();
        let used: &[&[u8]] = &[
            b"NO",
            b"CAPTION",
            b"A",
            b"E",
            b"X",
            b"Y",
            b"Z",
            b"SX",
            b"SY",
            b"WSX",
            b"WSY",
            b"CGID",
            b"REGIONID",
            b"DRAGID",
            b"ACTIVE",
            b"RESIZE",
            b"FULLSCREEN",
            b"MINIMIZE",
            b"MAXIMIZE",
            b"MAXMODE",
            b"MINMODE",
            b"CLOSEMODE",
            b"FULLSCREENBUTTON",
            b"FLASH",
            b"FLASHTIME",
            b"MENUID",
        ];
        self.graphics.unused(
            site,
            command,
            if empty_menu || self.menu_definitions.is_some() {
                used
            } else {
                &used[..used.len() - 1]
            },
        );
        if raw(command, b"DRAGID").is_some() {
            self.refresh_drag_mask()?;
        }
        Ok(())
    }

    pub(super) fn query(
        &mut self,
        site: Site,
        command: &VisualCommand<'_>,
    ) -> io::Result<VisualResult> {
        match command.name {
            b"WINDOWINFO" => self.window_info(command),
            b"CGINFO" => {
                self.graphics.unused(
                    site,
                    command,
                    &[
                        b"ID",
                        b"NO",
                        b"IDNO",
                        b"ONMOUSE",
                        b"ONMOUSE2",
                        b"SET",
                        b"SET2",
                        b"LET",
                    ],
                );
                self.hit(command)
            }
            b"DIALOG" => {
                self.graphics.unused(
                    site,
                    command,
                    &[
                        b"STR",
                        b"CAPTION",
                        b"OK",
                        b"YESNOCANCEL",
                        b"YESNO",
                        b"OKCANCEL",
                        b"INPUT",
                        b"LETSTR",
                        b"DEFSTR",
                        b"INPUTLIMIT",
                        b"DEFBUTTON",
                        b"ICON",
                        b"LET",
                    ],
                );
                self.dialog(command)
            }
            _ => Err(io::Error::other("unknown desktop query")),
        }
    }

    fn window_info(&self, command: &VisualCommand<'_>) -> io::Result<VisualResult> {
        let view = self.views[window_index(command)?].as_ref();
        let field = [
            b"EXIST".as_slice(),
            b"A",
            b"E",
            b"ACTIVE",
            b"CAPTION",
            b"X",
            b"Y",
            b"SX",
            b"SY",
            b"WSX",
            b"WSY",
            b"FULLSCREEN",
            b"FULLSCREEN2",
            b"DISPLAYNO",
            b"MINIMIZE",
        ]
        .into_iter()
        .find(|field| command.operand(field).is_some());
        let Some(field) = field else {
            return Ok(VisualResult::Unchanged);
        };
        if field == b"CAPTION" {
            return Ok(VisualResult::Text(
                view.map_or_else(Vec::new, |view| view.caption.clone()),
            ));
        }
        let Some(view) = view else {
            return Ok(VisualResult::Integer(0));
        };
        let number = match field {
            b"EXIST" => 1,
            b"A" => i64::from(view.alpha),
            b"E" => i64::from(view.enabled),
            b"ACTIVE" => i64::from(view.native.active()),
            b"X" => i64::from(view.native.position()?.0),
            b"Y" => i64::from(view.native.position()?.1),
            b"SX" => i64::from(view.logical(self.graphics.size).0),
            b"SY" => i64::from(view.logical(self.graphics.size).1),
            b"WSX" => i64::from(view.native.client_size()?.0),
            b"WSY" => i64::from(view.native.client_size()?.1),
            b"DISPLAYNO" => self.views[0]
                .as_ref()
                .ok_or_else(|| io::Error::other("missing main window"))?
                .native
                .display_number()?,
            b"FULLSCREEN" => i64::from(
                self.views[0]
                    .as_ref()
                    .is_some_and(|view| view.native.fullscreen()),
            ),
            b"FULLSCREEN2" => i64::from(
                self.views[0]
                    .as_ref()
                    .is_some_and(|view| view.native.maximized()),
            ),
            b"MINIMIZE" => i64::from(view.native.minimized()),
            _ => unreachable!(),
        };
        Ok(VisualResult::Integer(number))
    }

    fn hit(&self, command: &VisualCommand<'_>) -> io::Result<VisualResult> {
        let id = command_id(command)?;
        let (name, number) = self
            .graphics
            .layer_key(&id, number(command, self.graphics.version));
        let selected = self
            .views
            .iter()
            .enumerate()
            .filter_map(|(index, view)| Some((index, view.as_ref()?)))
            .filter(|(_, view)| name.starts_with(&view.root))
            .max_by_key(|(index, view)| (view.root.len(), std::cmp::Reverse(*index)));
        let pixel = selected.and_then(|(index, view)| {
            let (x, y, inside) = self.cursors[index];
            let (set_x, set_y) = (int(command, b"SET"), int(command, b"SET2"));
            if !inside && (set_x.is_none() || set_y.is_none()) {
                return None;
            }
            self.graphics.scene.pixel_at(
                &view.root,
                &name,
                number.unwrap_or_default(),
                (set_x.unwrap_or(x), set_y.unwrap_or(y)),
            )
        });
        let value = pixel.map_or(-1, |[r, g, b, a]| {
            if command.operand(b"ONMOUSE2").is_some() {
                i64::from(a)
            } else {
                i64::from(u32::from_be_bytes([0, r, g, b]))
            }
        });
        Ok(VisualResult::Integer(value))
    }

    fn dialog(&mut self, command: &VisualCommand<'_>) -> io::Result<VisualResult> {
        self.pointer.idle_since = None;
        self.pointer.hidden = false;
        for view in self.views.iter().flatten() {
            view.native.hide_cursor(false);
        }
        let view = self.views[0]
            .as_ref()
            .ok_or_else(|| io::Error::other("DIALOG requires a main window"))?;
        let text = |name| {
            let bytes = raw(command, name).unwrap_or_default();
            decode_text(bytes.split(|&byte| byte == 0).next().unwrap_or_default())
        };
        if command.operand(b"INPUT").is_some() {
            let default = raw(command, b"DEFSTR").unwrap_or_default();
            let limit = int(command, b"INPUTLIMIT").unwrap_or(0) as i32;
            let answer = view.native.input_dialog(
                self.graphics.version,
                &text(b"STR")?,
                &text(b"CAPTION")?,
                &text(b"DEFSTR")?,
                limit,
            );
            if self.dialog_closed() {
                return Ok(VisualResult::Closed);
            }
            return match answer? {
                Some(text) => Ok(VisualResult::DialogInput {
                    result: 1,
                    text: input_bytes(&text, default.len(), limit),
                }),
                None if command.operand(b"LETSTR").is_none() => Ok(VisualResult::Integer(1)),
                None => Err(io::Error::other(
                    "native DIALOG INPUT cancellation text is not established",
                )),
            };
        }
        let (text, caption) = (text(b"STR")?, text(b"CAPTION")?);
        let buttons = [
            (b"YESNOCANCEL".as_slice(), 3),
            (b"YESNO", 4),
            (b"OKCANCEL", 1),
        ]
        .into_iter()
        .find(|(name, _)| command.operand(name).is_some())
        .map_or(0, |(_, buttons)| buttons);
        let default = int(command, b"DEFBUTTON").unwrap_or(1);
        let default = match default {
            2 => 0x100,
            3 => 0x200,
            _ => 0,
        };
        let icon = match int(command, b"ICON") {
            Some(1) => 0x40,
            Some(2) => 0x20,
            Some(3) => 0x30,
            Some(4) => 0x10,
            _ => 0,
        };
        let flags = buttons | default | icon;
        let answer = view.native.dialog(&text, &caption, flags);
        if self.dialog_closed() {
            return Ok(VisualResult::Closed);
        }
        let result = match answer {
            1 | 6 => 1,
            7 => 2,
            2 if buttons == 3 => 3,
            2 => 2,
            _ => return Err(io::Error::last_os_error()),
        };
        Ok(VisualResult::Integer(result))
    }

    fn dialog_closed(&mut self) -> bool {
        self.collect_close_events();
        if self.closed {
            messages();
        }
        self.closed
    }

    pub(super) fn finish(self, words: usize) {
        eprintln!(
            "desktop: {} input rounds, {words} dialogue records, {} ms",
            self.frames,
            self.start.elapsed().as_millis()
        );
        for (requested, resolved, source) in self.graphics.fonts.resolved_faces {
            eprintln!("font {requested:?} resolved to {resolved:?} ({source})");
        }
        for (name, (site, count)) in self.graphics.stubs {
            eprintln!("stubbed {name}: {count} (first at {site})");
        }
    }
}

/// The engine shows a message and goes on (Drapri 0x449c22).
fn warn(command: &str, result: io::Result<()>) {
    if let Err(error) = result {
        eprintln!("warning: {command}: {error}");
    }
}

/// The CP932 bytes the ANSI dialog of the engine returns. Its limit counts
/// bytes and does not shorten a default text.
fn input_bytes(text: &str, default: usize, limit: i32) -> Vec<u8> {
    let typed = usize::try_from(limit).unwrap_or(0);
    let room = if typed == 0 || default > typed {
        0xfff
    } else {
        typed.min(0xfff)
    };
    let mut bytes = Vec::new();
    for char in text.chars() {
        let mut utf8 = [0; 4];
        let (encoded, _, failed) = SHIFT_JIS.encode(char.encode_utf8(&mut utf8));
        let encoded = if failed { b"?" } else { &*encoded };
        if bytes.len() + encoded.len() > room {
            break;
        }
        bytes.extend_from_slice(encoded);
    }
    bytes
}

fn window_index(command: &VisualCommand<'_>) -> io::Result<usize> {
    let index = int(command, b"NO").unwrap_or_default();
    if !(0..4).contains(&index) {
        return Err(io::Error::other("window NO must be 0 through 3"));
    }
    Ok(index as usize)
}

fn flag(command: &VisualCommand<'_>, name: &[u8]) -> Option<bool> {
    int(command, name).map(|value| value != 0)
}

fn byte_flag(command: &VisualCommand<'_>, name: &[u8]) -> Option<bool> {
    int(command, name).map(|value| value as u8 != 0)
}

fn coordinate(command: &VisualCommand<'_>, name: &[u8], current: i32) -> i32 {
    int(command, name).unwrap_or(i64::from(current)) as i32
}

fn milliseconds(duration: Duration) -> i64 {
    duration.as_millis().min(i64::MAX as u128) as i64
}

#[cfg(test)]
mod tests {
    use super::{Assets, Options, Play, Pointer, PointerInput, Site, View, VisualCommand};
    use yuris_core::vm::{VisualOperand, VisualResult};

    fn run(play: &mut Play, name: &[u8], numbers: &[(&str, i64)]) -> std::io::Result<()> {
        let site = Site {
            script: 0,
            offset: 0,
            line: 0,
            opcode: 0,
        };
        let operands = numbers
            .iter()
            .map(|(key, value)| VisualOperand::new(key.as_bytes(), VisualResult::Integer(*value)))
            .collect();
        let command = VisualCommand { name, operands };
        let mut assets = Assets::new(&std::env::temp_dir()).unwrap();
        play.visual(site, &command, &mut assets)
    }

    #[test]
    fn sound_background_switch_uses_the_main_window_and_low_byte() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            use std::sync::{Arc, atomic::Ordering};
            use std::time::Duration;
            let mut play = Play::new(
                Options::default(),
                (320, 200),
                b"Sound background",
                false,
                0,
            )
            .unwrap();
            yuris_desktop::testing::set_active(&play.views[0].as_ref().unwrap().native, false);
            run(&mut play, b"SYSTEM", &[("BACKGROUNDEXEC", 0)]).unwrap();
            assert!(play.sound_window.background.load(Ordering::Relaxed));
            yuris_desktop::testing::set_active(&play.views[0].as_ref().unwrap().native, true);
            run(&mut play, b"SYSTEM", &[("BACKGROUNDEXEC", 0x1_0000_0000)]).unwrap();
            assert!(!play.sound_window.background.load(Ordering::Relaxed));
            run(&mut play, b"SYSTEM", &[("BACKGROUNDEXEC", 1)]).unwrap();
            assert!(play.sound_window.background.load(Ordering::Relaxed));
            play.caption_pause_enabled(true);
            play.caption_pause_enabled(false);

            // The sound thread reads the state of this very window.
            let native = &play.views[0].as_ref().unwrap().native;
            assert!(Arc::ptr_eq(
                &play.sound_window.active,
                &native.sound_activity()
            ));
            assert!(Arc::ptr_eq(
                &play.sound_window.forced,
                &native.sound_pause()
            ));
            // Waiting for activation ends when the sound thread does, not when
            // another window has the focus.
            yuris_desktop::testing::set_active(native, false);
            let second = View::open(b"Second", (90, 70), Some(1)).unwrap();
            yuris_desktop::testing::set_active(&second.native, true);
            play.views[1] = Some(second);
            play.run_in_background = false;
            let failed = play.sound_window.failed.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(60));
                failed.store(true, Ordering::Release);
            });
            assert!(play.poll().unwrap().is_some());
            assert!(play.sound_window.failed.load(Ordering::Acquire));
        });
    }

    #[test]
    fn canvas_commands_update_the_draw_size_and_layer_query() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"Canvas test", false, 0).unwrap();
            play.graphics
                .scene
                .get_mut("scene/", 0, true)
                .unwrap()
                .unwrap();
            let view = play.views[0].as_ref().unwrap();
            let client = view.native.client_size().unwrap();

            play.dirty = false;
            run(&mut play, b"WINDOW", &[("SX", 640), ("SY", 400)]).unwrap();
            assert_eq!(play.graphics.layer_query(b"scene/", 0, b"SX").unwrap(), 640);
            assert!(play.dirty);

            play.dirty = false;
            run(&mut play, b"SYSTEM", &[("SY", 450)]).unwrap();
            let view = play.views[0].as_ref().unwrap();
            assert_eq!(view.logical(play.graphics.size), (640, 450));
            assert_eq!(play.graphics.layer_query(b"scene/", 0, b"SY").unwrap(), 450);
            assert_eq!(view.native.client_size().unwrap(), client);
            assert!(play.dirty);

            play.views[1] = Some(View::open(b"Secondary", (400, 300), Some(1)).unwrap());
            run(&mut play, b"WINDOW", &[("NO", 1), ("SX", 410)]).unwrap();
            assert_eq!(
                play.views[1].as_ref().unwrap().logical(play.graphics.size),
                (410, 300)
            );
            assert_eq!(play.graphics.size, (640, 450));
            play.graphics.scene.get_mut(":/w1/set/", 0, true).unwrap();
            let size =
                |name: &[u8], field: &[u8]| play.graphics.layer_query(name, 0, field).unwrap();
            assert_eq!(
                [size(b":/W1/set/", b"SX"), size(b":/W1/set/", b"SY")],
                [410, 300]
            );
            assert_eq!([size(b"scene/", b"SX"), size(b"scene/", b"SY")], [640, 450]);
            assert!(run(&mut play, b"WINDOW", &[("SX", 0)]).is_err());
            assert!(run(&mut play, b"SYSTEM", &[("SX", 0)]).is_err());
            assert_eq!(play.graphics.size, (640, 450));
        });
    }

    // Shown windows live on a desktop nobody switches to.
    fn play_on_hidden_desktop(version: u32, caption: &str) -> Play {
        yuris_desktop::testing::use_hidden_desktop();
        let mut play = Play::new(
            Options::default(),
            (320, 200),
            format!("{caption} 1").as_bytes(),
            true,
            version,
        )
        .unwrap();
        play.script_version(version);
        let second = format!("{caption} 2");
        play.views[1] = Some(View::open(second.as_bytes(), (200, 100), Some(1)).unwrap());
        play.views[1].as_ref().unwrap().native.show(true);
        play
    }

    #[test]
    fn the_input_round_reports_the_window_whose_button_was_pressed() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            // 500 reports only a blocked minimize, and reports it as 1.
            for (version, free, blocked) in [(481, 2, 2), (555, 2, 2), (500, 0, 1)] {
                let caption = format!("YU-RIS request {version}");
                let mut play = play_on_hidden_desktop(version, &caption);
                for (mode, expected) in [(1, free), (0, blocked)] {
                    run(&mut play, b"WINDOW", &[("NO", 1), ("MINMODE", mode)]).unwrap();
                    let native = &play.views[1].as_ref().unwrap().native;
                    yuris_desktop::testing::press_minimize(native);
                    let round = play.next_frame().unwrap().unwrap();
                    let expected = Some(expected).filter(|&window| window != 0);
                    assert_eq!(round.minimize_requested, expected, "{version} {mode}");
                    let native = &play.views[1].as_ref().unwrap().native;
                    assert_eq!(native.minimized(), mode == 1, "{version} {mode}");
                    native.minimize(false, false);
                    let round = play.next_frame().unwrap().unwrap();
                    assert_eq!(round.minimize_requested, None);
                }
            }
            for (mode, stored) in [(0, 0), (256, 0), (1, 1), (255, -1)] {
                let caption = format!("YU-RIS maximize {mode}");
                let mut play = play_on_hidden_desktop(555, &caption);
                run(&mut play, b"WINDOW", &[("NO", 1), ("MAXMODE", mode)]).unwrap();
                assert_eq!(play.views[1].as_ref().unwrap().max_mode, stored);
                run(&mut play, b"WINDOW", &[("NO", 1), ("MAXIMIZE", 1)]).unwrap();
                let round = play.next_frame().unwrap().unwrap();
                assert_eq!(round.maximize_requested, Some(2));
                let native = &play.views[1].as_ref().unwrap().native;
                assert_eq!(native.maximized(), stored != 0, "{mode}");
                let round = play.next_frame().unwrap().unwrap();
                assert_eq!(round.maximize_requested, None);
            }
        });
    }

    #[test]
    fn a_555_secondary_window_draws_on_its_own_beside_the_kept_main_window() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = play_on_hidden_desktop(555, "YU-RIS kept window");
            let paint = |play: &mut Play, name: &str, color: [u8; 4]| {
                let layer = play.graphics.scene.get_mut(name, 0, true).unwrap().unwrap();
                layer.bitmap = Some(yuris_host::Bitmap::solid(8, 8, color).unwrap());
                play.dirty = true;
            };
            let shown = |play: &mut Play| {
                // A frame after a late one draws nothing.
                while play.dirty {
                    play.next_frame().unwrap().unwrap();
                }
                [0, 1].map(|index| {
                    let native = &play.views[index].as_ref().unwrap().native;
                    let (size, rgba) = yuris_desktop::testing::presented_frame(native).unwrap();
                    (size, [rgba[0], rgba[1], rgba[2]])
                })
            };
            paint(&mut play, "back", [10, 20, 30, 255]);
            paint(&mut play, ":/w1/back", [40, 50, 60, 255]);
            assert_eq!(
                shown(&mut play),
                [((320, 200), [10, 20, 30]), ((200, 100), [40, 50, 60])]
            );
            // A change in the secondary window leaves the kept main bitmap
            // alone, and a change in the main window redraws only there.
            paint(&mut play, ":/w1/back", [70, 80, 90, 255]);
            assert_eq!(
                shown(&mut play),
                [((320, 200), [10, 20, 30]), ((200, 100), [70, 80, 90])]
            );
            paint(&mut play, "back", [100, 110, 120, 255]);
            assert_eq!(
                shown(&mut play),
                [((320, 200), [100, 110, 120]), ((200, 100), [70, 80, 90])]
            );
        });
    }

    #[test]
    fn only_a_system_close_that_closes_the_game_ends_the_wait_for_a_movie() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            for (mode, ends) in [(0, false), (2, true)] {
                let mut play = play_on_hidden_desktop(555, "YU-RIS movie close");
                run(&mut play, b"WINDOW", &[("CLOSEMODE", mode)]).unwrap();
                let native = &play.views[0].as_ref().unwrap().native;
                yuris_desktop::testing::post_system_command(native, 0xf060);
                assert_eq!(play.movie_wait().unwrap(), !ends, "{mode}");
                assert_eq!(play.movie_cancelled(), ends);
                let round = play.next_frame().unwrap();
                assert_eq!(round.is_none(), ends);
                assert_eq!(round.is_some_and(|round| round.close_requested), !ends);
            }
            let mut play = play_on_hidden_desktop(555, "YU-RIS movie close 2");
            for mode in [0, 3] {
                run(&mut play, b"WINDOW", &[("NO", 1), ("CLOSEMODE", mode)]).unwrap();
                let native = &play.views[1].as_ref().unwrap().native;
                yuris_desktop::testing::post_system_command(native, 0xf060);
                assert!(play.movie_wait().unwrap());
                let round = play.next_frame().unwrap().unwrap();
                assert_eq!(round.close_requested, mode == 0);
                assert_eq!(play.views[1].is_none(), mode == 3);
            }
        });
    }

    #[test]
    fn every_round_and_every_wait_shows_the_picture_that_is_due() {
        use yuris_host::movie::{MediaTime, MoviePlayback, MovieSurface, PresentedMovie};
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = play_on_hidden_desktop(555, "YU-RIS movie rounds");
            let playback = MoviePlayback::new(MediaTime::default(), false, 1, 1.0);
            playback.resize((4, 4));
            playback.play(1);
            let rect = super::MovieRect::default();
            play.movies([Some((playback.clone(), rect)), None]).unwrap();
            for wait in [false, true] {
                playback.queue_video(PresentedMovie {
                    pts_ns: 0,
                    end_ns: 1,
                    surface: std::sync::Arc::new(MovieSurface {
                        size: (4, 4),
                        bgra: vec![0; 64],
                    }),
                });
                if wait {
                    play.movie_wait().unwrap();
                } else {
                    play.pump().unwrap();
                }
                assert_eq!(playback.queue_levels().0, 0, "{wait}");
            }
        });
    }

    #[test]
    fn the_last_picture_is_in_the_window_when_a_movie_has_ended() {
        use crate::run::{Display, movie::live};
        use std::time::{Duration, Instant};
        use yuris_core::vm::{Host, MovieBackend, MovieEvent, MovieFile, MovieReply};
        yuris_desktop::testing::on_hidden_desktop(move || {
            let path = std::env::temp_dir();
            let path = path.join(format!("yuris-movie-end-{}.mpg", std::process::id()));
            std::fs::write(&path, live::tests::fixture_packets(10)).unwrap();
            let fixture = super::ymv_tests::Fixture::new();
            let mut host = fixture.host(555);
            let Some(Display::Desktop(play)) = &host.display else {
                panic!("no desktop host")
            };
            let bus = play.sound_window.movies.clone();
            host.movie.live = Some(live::LiveMovies::new(bus));
            let file = MovieFile {
                name: b"end.mpg".to_vec(),
                path: path.clone(),
            };
            let play = MovieEvent::Play {
                backend: MovieBackend::DirectShow,
                generation: 1,
                file: Some(&file),
                rect: super::MovieRect::default(),
                volume: 256,
                reuse: false,
            };
            assert_eq!(host.movie_event(555, play).unwrap(), MovieReply::Started);
            let views = host.movie.live.as_ref().unwrap().views();
            let playback = views[0].as_ref().unwrap().0.clone();
            let deadline = Instant::now() + Duration::from_secs(20);
            while host.movie_completed().unwrap()[0].is_none() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
            // It was made for another size than this one.
            playback.resize((7, 7));
            assert_eq!(playback.stale(), Some(360_000_000));
            std::fs::remove_file(path).unwrap();
        });
    }

    #[test]
    fn a_wait_for_a_movie_moves_neither_clock() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = play_on_hidden_desktop(555, "YU-RIS movie clock");
            let clock = play.clock.clone();
            let paused = play.paused;
            for _ in 0..5 {
                assert!(play.movie_wait().unwrap());
            }
            assert_eq!(play.clock, clock);
            assert_eq!(play.paused, paused);
        });
    }

    #[test]
    fn movie_state_gates_the_full_screen_command_and_the_window_size() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = play_on_hidden_desktop(500, "YU-RIS movie gates");
            let size = |play: &Play| {
                let native = &play.views[0].as_ref().unwrap().native;
                (native.client_size().unwrap(), native.fullscreen())
            };
            let before = size(&play);
            play.movie_window_state(1, true, false);
            run(&mut play, b"WINDOW", &[("FULLSCREEN", 1)]).unwrap();
            assert_eq!(size(&play), before);
            let native = &mut play.views[0].as_mut().unwrap().native;
            native.resize_client((77, 55)).unwrap();
            assert_eq!(size(&play), before);
            play.movie_window_state(1, false, false);
            run(&mut play, b"WINDOW", &[("FULLSCREEN", 1)]).unwrap();
            assert!(size(&play).1);
        });
    }

    #[test]
    fn minimize_and_maximize_follow_the_engine_version() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            // Whether the window ends up minimized, and whether it stays visible.
            for (version, mode, minimized, visible) in [
                (481, -1, false, true),
                (481, 0, false, true),
                (481, 1, true, false),
                (481, 2, true, true),
                (481, 3, true, false),
                (555, -1, false, true),
                (555, 0, false, true),
                (555, 1, true, true),
                (555, 2, true, false),
                (555, 3, false, true),
                (500, 1, true, true),
                (500, 2, true, true),
                (247, 1, true, true),
                (290, 1, true, true),
            ] {
                let caption = format!("YU-RIS state {version} {mode}");
                let mut play = play_on_hidden_desktop(version, &caption);
                run(&mut play, b"WINDOW", &[("MINIMIZE", mode)]).unwrap();
                let native = &play.views[0].as_ref().unwrap().native;
                let state = (native.minimized(), native.visible());
                assert_eq!(state, (minimized, visible), "{version} {mode}");
            }

            let mut play = play_on_hidden_desktop(555, "YU-RIS full screen");
            run(&mut play, b"WINDOW", &[("FULLSCREEN", 1), ("MAXIMIZE", 1)]).unwrap();
            let round = play.next_frame().unwrap().unwrap();
            assert_eq!(round.maximize_requested, None);
            run(&mut play, b"WINDOW", &[("FULLSCREEN", 0), ("MAXIMIZE", 1)]).unwrap();
            let round = play.next_frame().unwrap().unwrap();
            assert_eq!(round.maximize_requested, Some(1));
        });
    }

    #[test]
    fn windowinfo_reports_the_canvas_of_its_own_window() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"Info test", false, 0).unwrap();
            play.views[1] = Some(View::open(b"Info test 2", (90, 70), Some(1)).unwrap());
            run(&mut play, b"WINDOW", &[("SX", 640), ("SY", 400)]).unwrap();
            let mut info = |window, field: &str| {
                let site = Site {
                    script: 0,
                    offset: 0,
                    line: 0,
                    opcode: 0,
                };
                let operand = |key: &'static str, value| (key, VisualResult::Integer(value));
                let operands = [operand("NO", window)]
                    .into_iter()
                    .map(|(key, value)| VisualOperand::new(key.as_bytes(), value))
                    .chain([VisualOperand::new(
                        field.as_bytes(),
                        VisualResult::Integer(0),
                    )])
                    .collect();
                let command = VisualCommand {
                    name: b"WINDOWINFO",
                    operands,
                };
                match play.query(site, &command).unwrap() {
                    VisualResult::Integer(value) => value,
                    _ => panic!("not a number"),
                }
            };
            assert_eq!([info(0, "SX"), info(0, "SY")], [640, 400]);
            assert_eq!([info(1, "SX"), info(1, "SY")], [90, 70]);
            assert_eq!([info(2, "SX"), info(2, "EXIST")], [0, 0]);
        });
    }

    #[test]
    fn cursor_auto_hide_starts_on_and_waits_for_a_key_before_555() {
        // Four-leaf 0x405766, Eroge 0x406a66, euphoria 0x410172, Erewhon
        // 0x41a956 and Maggot 0x41a7c6 test the any-key counter before
        // starting the interval. Neko-nin 0x410bba and Sacrifice 0x410132
        // start it on every round.
        for version in [247, 290, 481, 500, 555] {
            let mut pointer = Pointer::new(version);
            assert_eq!((pointer.mode, pointer.timeout_ms), (1, 2500));
            assert!(!pointer.hidden(100, PointerInput::default()));
            let hides_at_rest = pointer.hidden(2601, PointerInput::default());
            assert_eq!(hides_at_rest, version == 555, "{version}");
            assert!(!pointer.hidden(
                2602,
                PointerInput {
                    moved: true,
                    ..PointerInput::default()
                }
            ));
            // A released key leaves the interval running.
            assert!(!pointer.hidden(
                3000,
                PointerInput {
                    key: true,
                    ..PointerInput::default()
                }
            ));
            assert!(!pointer.hidden(5500, PointerInput::default()));
            assert!(pointer.hidden(5501, PointerInput::default()), "{version}");
        }
    }

    #[test]
    fn cursor_activity_counts_only_while_the_interval_runs() {
        // Four-leaf 0x40579d skips the activity checks without an interval.
        let mut pointer = Pointer::new(481);
        pointer.hidden = true;
        assert!(pointer.hidden(
            100,
            PointerInput {
                moved: true,
                clicked: true,
                wheel: true,
                ..PointerInput::default()
            }
        ));
        assert!(!pointer.hidden(
            101,
            PointerInput {
                key: true,
                moved: true,
                ..PointerInput::default()
            }
        ));
        // 555 always runs the interval while auto-hide is on.
        let mut pointer = Pointer::new(555);
        pointer.hidden = true;
        assert!(!pointer.hidden(
            100,
            PointerInput {
                moved: true,
                ..PointerInput::default()
            }
        ));
    }

    #[test]
    fn cursor_timeout_uses_mouse_idle_time_and_only_enabled_activity() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut pointer = Pointer {
                timeout_ms: 25,
                respond_to_click: false,
                ..Pointer::new(555)
            };
            assert!(!pointer.hidden(100, PointerInput::default()));
            assert!(!pointer.hidden(125, PointerInput::default()));
            assert!(pointer.hidden(
                126,
                PointerInput {
                    clicked: true,
                    ..PointerInput::default()
                }
            ));
            assert!(!pointer.hidden(
                127,
                PointerInput {
                    wheel: true,
                    ..PointerInput::default()
                }
            ));
            assert!(!pointer.hidden(200, PointerInput::default()));
            assert!(pointer.hidden(226, PointerInput::default()));
            pointer.timeout_ms = 1000;
            assert!(pointer.hidden(227, PointerInput::default()));
            assert!(!pointer.hidden(
                228,
                PointerInput {
                    moved: true,
                    ..PointerInput::default()
                }
            ));
            pointer.set_mode(0);
            assert!(pointer.hidden(
                229,
                PointerInput {
                    moved: true,
                    ..PointerInput::default()
                }
            ));
            pointer.set_mode(2);
            assert!(!pointer.hidden(230, PointerInput::default()));
            pointer.set_mode(3);
            assert_eq!(pointer.mode, 2);
            pointer.set_mode(1);
            pointer.timeout_ms = u32::MAX;
            assert!(pointer.hidden(231, PointerInput::default()));
        });
    }

    fn window_query(play: &mut Play, fields: &[&str]) -> VisualResult {
        play.query(
            Site {
                script: 0,
                offset: 0,
                line: 0,
                opcode: 0,
            },
            &VisualCommand {
                name: b"WINDOWINFO",
                operands: fields
                    .iter()
                    .map(|field| VisualOperand::new(field.as_bytes(), VisualResult::Integer(0)))
                    .collect(),
            },
        )
        .unwrap()
    }

    #[test]
    fn c3_windowinfo_preserves_fields_the_native_handler_does_not_write() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"Info fields", false, 0).unwrap();
            for field in ["Z", "MAXMODE", "MINMODE", "CLOSEMODE"] {
                assert!(
                    matches!(window_query(&mut play, &[field]), VisualResult::Unchanged),
                    "{field}"
                );
            }
            assert!(matches!(
                window_query(&mut play, &[]),
                VisualResult::Unchanged
            ));
        });
    }

    #[test]
    fn c3_windowinfo_uses_native_field_priority() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"Info priority", false, 0).unwrap();
            run(&mut play, b"WINDOW", &[("E", 0)]).unwrap();
            assert!(matches!(
                window_query(&mut play, &["SX", "E"]),
                VisualResult::Integer(0)
            ));
            assert!(matches!(
                window_query(&mut play, &["CAPTION", "EXIST"]),
                VisualResult::Integer(1)
            ));
        });
    }

    #[test]
    fn c3_window_alpha_keeps_the_signed_operand_for_query() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"Window alpha", false, 0).unwrap();
            assert!(matches!(
                window_query(&mut play, &["A"]),
                VisualResult::Integer(256)
            ));
            for (operand, stored) in [(113, 113), (300, 300), (-1, -1), (0x1_0000_0001, 1)] {
                run(&mut play, b"WINDOW", &[("A", operand)]).unwrap();
                assert!(
                    matches!(window_query(&mut play, &["A"]), VisualResult::Integer(value) if value == stored)
                );
            }
        });
    }

    #[test]
    fn c3_window_visibility_uses_a_signed_byte() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = play_on_hidden_desktop(555, "YU-RIS signed visibility");
            for (operand, stored, visible) in [(255, -1, false), (256, 0, false), (257, 1, true)] {
                run(&mut play, b"WINDOW", &[("E", operand)]).unwrap();
                assert_eq!(
                    play.views[0].as_ref().unwrap().native.visible(),
                    visible,
                    "{operand}"
                );
                assert!(
                    matches!(window_query(&mut play, &["E"]), VisualResult::Integer(value) if value == stored)
                );
            }
        });
    }

    #[test]
    fn c3_mouse_unknown_system_cursor_falls_back_to_arrow() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"Cursor fallback", false, 0).unwrap();
            for shape in [-1, 14, i64::MAX] {
                run(&mut play, b"MOUSE", &[("CURSOR", shape)]).unwrap();
            }
        });
    }

    #[test]
    fn c3_mouse_and_input_keep_the_native_integer_widths() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"Input widths", false, 0).unwrap();
            run(
                &mut play,
                b"INPUT",
                &[("KEY", 256), ("MOUSE", 256), ("PAD", 256)],
            )
            .unwrap();
            assert!(!play.accept_keyboard);
            assert!(!play.accept_mouse);
            assert!(!play.accept_pad);
            run(
                &mut play,
                b"INPUT",
                &[("KEY", 257), ("MOUSE", -1), ("PAD", -1)],
            )
            .unwrap();
            assert!(play.accept_keyboard);
            assert!(play.accept_mouse);
            assert!(play.accept_pad);
            assert!(play.graphics.stubs.is_empty());
            run(
                &mut play,
                b"MOUSE",
                &[
                    ("MODE", 3),
                    ("MOVE", 256),
                    ("CLICK", -1),
                    ("WHEEL", 257),
                    ("TIME", 0x1_0000_0019),
                    ("CURSOR", 1),
                ],
            )
            .unwrap();
            assert_eq!(play.pointer.mode, 1);
            assert!(!play.pointer.respond_to_move);
            assert!(play.pointer.respond_to_click);
            assert!(play.pointer.respond_to_wheel);
            assert_eq!(play.pointer.timeout_ms, 25);
            let expected =
                yuris_desktop::testing::cursor_handle(&play.views[0].as_ref().unwrap().native);
            run(&mut play, b"MOUSE", &[("CURSOR", 0)]).unwrap();
            assert_ne!(
                yuris_desktop::testing::cursor_handle(&play.views[0].as_ref().unwrap().native),
                expected
            );
            run(&mut play, b"MOUSE", &[("CURSOR", 0x1_0000_0001)]).unwrap();
            assert_eq!(
                yuris_desktop::testing::cursor_handle(&play.views[0].as_ref().unwrap().native),
                expected
            );
        });
    }

    #[test]
    fn c3_mouse_warp_uses_native_units_and_preserves_the_other_client_axis() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            yuris_desktop::testing::use_hidden_desktop();
            for version in [247, 290, 481, 500, 555] {
                let mut play =
                    Play::new(Options::default(), (800, 600), b"Warp", false, 0).unwrap();
                play.script_version(version);
                play.views[0]
                    .as_ref()
                    .unwrap()
                    .native
                    .resize_client((1000, 750))
                    .unwrap();
                play.views[0]
                    .as_ref()
                    .unwrap()
                    .native
                    .set_mouse_position((250, 360))
                    .unwrap();
                play.cursors[0] = (-900, -900, false);
                run(&mut play, b"MOUSE", &[("X", 0x1_0000_0007)]).unwrap();
                let expected = if version == 555 { 8 } else { 7 };
                assert_eq!(
                    play.views[0]
                        .as_ref()
                        .unwrap()
                        .native
                        .mouse_position()
                        .unwrap(),
                    (expected, 360),
                    "{version}"
                );
                run(&mut play, b"MOUSE", &[("Y", -1)]).unwrap();
                assert_eq!(
                    play.views[0]
                        .as_ref()
                        .unwrap()
                        .native
                        .mouse_position()
                        .unwrap(),
                    (expected, -1),
                    "{version}"
                );
            }
        });
    }

    #[test]
    fn c3_mouse_move_is_key_seven_and_input_controls_cursor_visibility() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            yuris_desktop::testing::use_hidden_desktop();
            let mut play =
                Play::new(Options::default(), (320, 200), b"Move input", false, 0).unwrap();
            yuris_desktop::testing::set_active(&play.views[0].as_ref().unwrap().native, true);
            yuris_desktop::testing::send_mouse_move(&play.views[0].as_ref().unwrap().native);
            assert!(play.next_frame().unwrap().unwrap().keys[7]);
            assert!(!play.next_frame().unwrap().unwrap().keys[7]);
            run(&mut play, b"INPUT", &[("MOUSE", 0)]).unwrap();
            assert!(play.pointer.hidden(0, PointerInput::default()));
            yuris_desktop::testing::send_mouse_move(&play.views[0].as_ref().unwrap().native);
            assert!(!play.next_frame().unwrap().unwrap().keys[7]);
            run(&mut play, b"INPUT", &[("MOUSE", 1)]).unwrap();
            assert!(!play.pointer.hidden(0, PointerInput::default()));
            run(&mut play, b"INPUT", &[("MOUSE", 256)]).unwrap();
            assert!(!play.pointer.hidden(0, PointerInput::default()));
            run(&mut play, b"INPUT", &[("MOUSE", 1)]).unwrap();
            run(&mut play, b"INPUT", &[("MOUSE", -1)]).unwrap();
            run(&mut play, b"INPUT", &[("MOUSE", 0)]).unwrap();
            assert!(!play.pointer.hidden(0, PointerInput::default()));
        });
    }

    #[test]
    fn c3_pad_frame_merges_native_slots_without_foreground_keyboard_input() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            yuris_desktop::testing::use_hidden_desktop();
            let mut play =
                Play::new(Options::default(), (320, 200), b"PAD merge", false, 0).unwrap();
            play.graphics.version = 555;
            yuris_desktop::testing::set_active(&play.views[0].as_ref().unwrap().native, false);
            let _pads = yuris_desktop::testing::fix_gamepads(
                &mut play.gamepads,
                &[(0x8000, 0x7ffe, 0x8000_0001)],
            );
            run(&mut play, b"INPUT", &[("KEY", 0), ("MOUSE", 0), ("PAD", 1)]).unwrap();
            let frame = play.next_frame().unwrap().unwrap();
            let held: Vec<_> = frame
                .keys
                .iter()
                .enumerate()
                .filter_map(|(index, &down)| down.then_some(index))
                .collect();
            assert_eq!(held, [0x180, 0x183, 0x184, 0x1a3]);
            run(&mut play, b"INPUT", &[("PAD", 0)]).unwrap();
            assert!(
                !play
                    .next_frame()
                    .unwrap()
                    .unwrap()
                    .keys
                    .into_iter()
                    .any(|down| down)
            );
        });
    }

    #[test]
    fn only_the_engines_that_import_joygetposex_poll_the_pad() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            yuris_desktop::testing::use_hidden_desktop();
            let mut play = Play::new(Options::default(), (320, 200), b"PAD", false, 0).unwrap();
            let _pads = yuris_desktop::testing::fix_gamepads(
                &mut play.gamepads,
                &[(0x8000, 0x8000, 0x8000_0001)],
            );
            run(&mut play, b"INPUT", &[("PAD", 1)]).unwrap();
            for version in [247, 290, 500, 481, 555] {
                play.graphics.version = version;
                let frame = play.next_frame().unwrap().unwrap();
                let polled = frame.keys[0x180..].iter().any(|&down| down);
                assert_eq!(polled, matches!(version, 481 | 555), "{version}");
            }
        });
    }

    #[test]
    fn a_region_the_system_rejects_does_not_end_the_session() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            yuris_desktop::testing::use_hidden_desktop();
            let mut play = Play::new(Options::default(), (320, 200), b"Region", false, 0).unwrap();
            // A checkerboard needs more rectangles than a region may have.
            let mut bitmap = yuris_host::Bitmap::solid(128, 64, [255; 4]).unwrap();
            for (x, y, pixel) in bitmap.pixels_mut().unwrap().enumerate_pixels_mut() {
                if (x + y) % 2 == 0 {
                    pixel.0 = [0, 0, 0, 255];
                }
            }
            let layer = play.graphics.scene.get_mut("region", 0, true).unwrap();
            layer.unwrap().bitmap = Some(bitmap);
            let site = Site {
                script: 0,
                offset: 0,
                line: 0,
                opcode: 0,
            };
            let command = VisualCommand {
                name: b"WINDOW",
                operands: vec![VisualOperand::new(
                    b"REGIONID",
                    VisualResult::Text(b"region".to_vec()),
                )],
            };
            let mut assets = Assets::new(&std::env::temp_dir()).unwrap();
            play.visual(site, &command, &mut assets).unwrap();
        });
    }

    #[test]
    fn c3_fps_set_changes_the_next_frame_period() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = Play::new(Options::default(), (320, 200), b"FPS", false, 0).unwrap();
            run(&mut play, b"FPS", &[("SET", 40)]).unwrap();
            let now = play.start;
            assert_eq!(
                play.clock.next(now).duration_since(now),
                std::time::Duration::from_millis(25)
            );
        });
    }

    #[test]
    fn c3_fps_skip_defers_presentation_and_retains_the_dirty_frame() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"FPS skip", false, 0).unwrap();
            run(&mut play, b"FPS", &[("SET", 40), ("SKIP", 1)]).unwrap();
            play.clock
                .next(play.start + std::time::Duration::from_millis(100));
            assert!(play.clock.skips_frame());
            play.next_frame().unwrap().unwrap();
            assert!(play.dirty);
            play.next_frame().unwrap().unwrap();
            assert!(!play.dirty);
            assert!(play.graphics.stubs.is_empty());
        });
    }

    #[test]
    fn dialog_input_returns_cp932_bytes_within_the_byte_limit() {
        for (text, default, limit, expected) in [
            ("あb", 0, 0, b"\x82\xa0b".as_slice()),
            ("あいう", 0, -1, b"\x82\xa0\x82\xa2\x82\xa4"),
            ("あいう", 0, 4, b"\x82\xa0\x82\xa2"),
            ("aあい", 3, 4, b"a\x82\xa0"),
            ("a𠮷é①", 0, 0, b"a??\x87\x40"),
            ("あいう", 5, 4, b"\x82\xa0\x82\xa2\x82\xa4"),
        ] {
            assert_eq!(super::input_bytes(text, default, limit), expected, "{text}");
        }
        let long = super::input_bytes(&"あ".repeat(4096), 0, 5000);
        assert_eq!(long.len(), 4094);
    }

    #[test]
    fn c3_dialog_input_is_selected_by_presence_and_returns_both_destinations() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            yuris_desktop::testing::use_hidden_desktop();
            let mut play = Play::new(Options::default(), (320, 200), b"Input", false, 0).unwrap();
            play.pointer.set_mode(0);
            yuris_desktop::testing::answer_next_input(Some("abcd"));
            let result = play
                .query(
                    Site {
                        script: 0,
                        offset: 0,
                        line: 0,
                        opcode: 0,
                    },
                    &VisualCommand {
                        name: b"DIALOG",
                        operands: vec![
                            VisualOperand::new(b"INPUT", VisualResult::Integer(0)),
                            VisualOperand::new(b"INPUTLIMIT", VisualResult::Integer(2)),
                            VisualOperand::new(b"LET", VisualResult::Integer(0)),
                            VisualOperand::new(b"LETSTR", VisualResult::Text(Vec::new())),
                            VisualOperand::new(b"DEFSTR", VisualResult::Text(b"old".to_vec())),
                        ],
                    },
                )
                .unwrap();
            assert!(
                matches!(result, VisualResult::DialogInput { result: 1, text } if text == b"ab")
            );
            assert!(!play.pointer.hidden(0, PointerInput::default()));
            assert!(play.graphics.stubs.is_empty());
        });
    }

    #[test]
    fn c3_mouse_custom_cursor_uses_cpu_pixels_and_unsigned_hotspots() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"Custom cursor", false, 0).unwrap();
            play.views[1] = Some(View::open(b"Custom cursor 2", (90, 70), Some(1)).unwrap());
            let secondary_cursor =
                yuris_desktop::testing::cursor_handle(&play.views[1].as_ref().unwrap().native);
            let layer = play
                .graphics
                .scene
                .get_mut("cursor", 0, true)
                .unwrap()
                .unwrap();
            layer.bitmap = Some(yuris_host::Bitmap::solid(3, 2, [17, 51, 209, 127]).unwrap());
            layer.texture = Some(yuris_host::Texture::upload(
                &yuris_host::Bitmap::solid(1, 1, [255; 4]).unwrap(),
            ));
            layer.visible = false;
            layer.opacity = 0;
            layer.position = (100, 200);
            let set = |play: &mut Play, name: &[u8], numbers: &[(&str, i64)]| {
                let operands =
                    std::iter::once(VisualOperand::new(b"ID", VisualResult::Text(name.to_vec())))
                        .chain(numbers.iter().map(|(key, value)| {
                            VisualOperand::new(key.as_bytes(), VisualResult::Integer(*value))
                        }))
                        .collect();
                play.visual(
                    Site {
                        script: 0,
                        offset: 0,
                        line: 0,
                        opcode: 0,
                    },
                    &VisualCommand {
                        name: b"MOUSE",
                        operands,
                    },
                    &mut Assets::new(&std::env::temp_dir()).unwrap(),
                )
                .unwrap();
            };
            set(
                &mut play,
                b"CURSOR",
                &[("CURSOR", 3), ("HX", 65_537), ("HY", 65_536)],
            );
            let native = &play.views[0].as_ref().unwrap().native;
            let snapshot = yuris_desktop::testing::cursor_image(native).unwrap();
            assert_eq!(snapshot.size, (3, 2));
            assert_eq!(snapshot.hotspot, (1, 0));
            assert_eq!(snapshot.rgba, [17, 51, 209, 127].repeat(6));
            assert_eq!(
                yuris_desktop::testing::cursor_handle(&play.views[1].as_ref().unwrap().native),
                secondary_cursor
            );
            // The cursor retains its own copy when the CG bitmap changes.
            play.graphics
                .scene
                .get_mut("cursor", 0, false)
                .unwrap()
                .unwrap()
                .bitmap = None;
            set(&mut play, b"cursor", &[]);
            set(&mut play, b"missing", &[]);
            run(&mut play, b"MOUSE", &[("HX", 7), ("HY", 9)]).unwrap();
            assert_eq!(
                yuris_desktop::testing::cursor_image(&play.views[0].as_ref().unwrap().native)
                    .unwrap(),
                snapshot
            );
            assert!(play.graphics.stubs.is_empty());
        });
    }

    #[test]
    fn c3_window_activation_and_fullscreen_button_require_one() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = play_on_hidden_desktop(555, "YU-RIS flags");
            play.views[1].as_ref().unwrap().native.activate();
            for value in [0, 2, -1, 0x1_0000_0001] {
                run(
                    &mut play,
                    b"WINDOW",
                    &[("ACTIVE", value), ("FULLSCREENBUTTON", value)],
                )
                .unwrap();
                assert!(
                    yuris_desktop::testing::has_focus(&play.views[1].as_ref().unwrap().native),
                    "{value}"
                );
                assert!(
                    !yuris_desktop::testing::maximize_button(
                        &play.views[0].as_ref().unwrap().native
                    ),
                    "{value}"
                );
            }
            run(
                &mut play,
                b"WINDOW",
                &[("ACTIVE", 1), ("FULLSCREENBUTTON", 1)],
            )
            .unwrap();
            assert!(yuris_desktop::testing::has_focus(
                &play.views[0].as_ref().unwrap().native
            ));
            assert!(yuris_desktop::testing::maximize_button(
                &play.views[0].as_ref().unwrap().native
            ));
        });
    }

    #[test]
    fn c3_window_fullscreen_is_main_window_state() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = play_on_hidden_desktop(555, "YU-RIS global fullscreen");
            run(&mut play, b"WINDOW", &[("NO", 1), ("FULLSCREEN", 1)]).unwrap();
            assert!(!play.views[1].as_ref().unwrap().native.fullscreen());
            run(&mut play, b"WINDOW", &[("FULLSCREEN", 1)]).unwrap();
            let query = VisualCommand {
                name: b"WINDOWINFO",
                operands: vec![
                    VisualOperand::new(b"NO", VisualResult::Integer(1)),
                    VisualOperand::new(b"FULLSCREEN", VisualResult::Integer(1)),
                ],
            };
            assert!(matches!(
                play.window_info(&query).unwrap(),
                VisualResult::Integer(1)
            ));
            run(&mut play, b"WINDOW", &[("FULLSCREENBUTTON", 0)]).unwrap();
            run(&mut play, b"WINDOW", &[("FULLSCREEN", 0)]).unwrap();
            assert!(yuris_desktop::testing::maximize_button(
                &play.views[0].as_ref().unwrap().native
            ));
        });
    }

    #[test]
    fn c3_window_region_uses_the_cpu_mask_on_the_main_window() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = Play::new(Options::default(), (320, 200), b"Region", false, 0).unwrap();
            play.views[1] = Some(View::open(b"Region 2", (90, 70), Some(1)).unwrap());
            let layer = play
                .graphics
                .scene
                .get_mut("mask", 0, true)
                .unwrap()
                .unwrap();
            layer.bitmap = Some(yuris_host::Bitmap::solid(2, 2, [17, 0, 0, 0]).unwrap());
            layer.visible = false;
            layer.position = (100, 200);
            let command = VisualCommand {
                name: b"WINDOW",
                operands: vec![
                    VisualOperand::new(b"NO", VisualResult::Integer(1)),
                    VisualOperand::new(b"REGIONID", VisualResult::Text(b"MASK".to_vec())),
                ],
            };
            let mut assets = Assets::new(&std::env::temp_dir()).unwrap();
            play.visual(
                Site {
                    script: 0,
                    offset: 0,
                    line: 0,
                    opcode: 0,
                },
                &command,
                &mut assets,
            )
            .unwrap();
            let main = &play.views[0].as_ref().unwrap().native;
            assert_eq!(
                yuris_desktop::testing::region_contains(main, (0, 0)),
                Some(true)
            );
            assert_eq!(
                yuris_desktop::testing::region_contains(main, (0, 1)),
                Some(false)
            );
            assert_eq!(
                yuris_desktop::testing::region_contains(
                    &play.views[1].as_ref().unwrap().native,
                    (0, 0)
                ),
                None
            );
            assert!(play.graphics.stubs.is_empty());
        });
    }

    #[test]
    fn c3_window_drag_reads_live_cpu_rgb_and_group_positions() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = Play::new(Options::default(), (320, 200), b"Drag", false, 0).unwrap();
            let group = play
                .graphics
                .scene
                .get_mut("group/", 0, true)
                .unwrap()
                .unwrap();
            group.position = (1, 1);
            let mask = play
                .graphics
                .scene
                .get_mut("group/mask", 0, true)
                .unwrap()
                .unwrap();
            mask.position = (1, 0);
            mask.visible = false;
            mask.bitmap = Some(yuris_host::Bitmap::solid(3, 2, [17, 0, 0, 0]).unwrap());
            let command = VisualCommand {
                name: b"WINDOW",
                operands: vec![VisualOperand::new(
                    b"DRAGID",
                    VisualResult::Text(b"GROUP/MASK".to_vec()),
                )],
            };
            play.visual(
                Site {
                    script: 0,
                    offset: 0,
                    line: 0,
                    opcode: 0,
                },
                &command,
                &mut Assets::new(&std::env::temp_dir()).unwrap(),
            )
            .unwrap();
            let native = &play.views[0].as_ref().unwrap().native;
            assert!(yuris_desktop::testing::drag_hit(native, (2, 1)));
            for miss in [(1, 1), (3, 1), (2, 0), (2, 2)] {
                assert!(!yuris_desktop::testing::drag_hit(native, miss), "{miss:?}");
            }
            // A press where the last round saw the mouse drags the window.
            yuris_desktop::testing::count_modal_loops(native);
            native.set_mouse_position((2, 1)).unwrap();
            play.next_frame().unwrap().unwrap();
            let native = &play.views[0].as_ref().unwrap().native;
            yuris_desktop::testing::press_left(native);
            assert_eq!(yuris_desktop::testing::modal_loops(native), 0);
            for _ in 0..2 {
                play.next_frame().unwrap().unwrap();
            }
            let native = &play.views[0].as_ref().unwrap().native;
            assert_eq!(yuris_desktop::testing::modal_loops(native), 1);
            yuris_desktop::testing::release_left(native);
            play.graphics
                .scene
                .get_mut("group/mask", 0, false)
                .unwrap()
                .unwrap()
                .bitmap = Some(yuris_host::Bitmap::solid(3, 2, [0, 0, 0, 255]).unwrap());
            play.dirty = true;
            play.next_frame().unwrap().unwrap();
            assert!(!yuris_desktop::testing::drag_hit(
                &play.views[0].as_ref().unwrap().native,
                (2, 1)
            ));
            assert!(play.graphics.stubs.is_empty());
        });
    }

    #[test]
    fn mouse_buttons_count_inside_the_client_or_while_captured() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = Play::new(Options::default(), (320, 200), b"Buttons", true, 0).unwrap();
            yuris_desktop::testing::set_active(&play.views[0].as_ref().unwrap().native, true);
            let round = |play: &mut Play, at, press| {
                let native = &play.views[0].as_ref().unwrap().native;
                native.set_mouse_position(at).unwrap();
                if press {
                    yuris_desktop::testing::press_left(native);
                }
                let frame = play.next_frame().unwrap().unwrap();
                (frame.keys[1], frame.mouse_pressed)
            };
            let (inside, outside) = ((10, 10), (-10, 10));
            yuris_desktop::testing::hold_keys(&[1]);
            assert_eq!(round(&mut play, inside, false), (true, None));
            assert_eq!(round(&mut play, outside, false), (false, None));
            yuris_desktop::testing::hold_keys(&[]);
            assert_eq!(round(&mut play, inside, false), (false, None));
            // A captured button stays down outside, but only a press inside
            // the canvas is a new one.
            assert_eq!(round(&mut play, inside, true), (true, Some(1)));
            assert_eq!(round(&mut play, outside, false), (true, None));
            assert_eq!(round(&mut play, outside, true), (true, None));
        });
    }

    #[test]
    fn a_held_key_starts_the_cursor_interval_before_555() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"Cursor keys", true, 481).unwrap();
            play.script_version(481);
            let native = &play.views[0].as_ref().unwrap().native;
            yuris_desktop::testing::set_active(native, true);
            native.set_mouse_position((10, 10)).unwrap();
            let round = |play: &mut Play, keys: &[u8]| {
                yuris_desktop::testing::hold_keys(keys);
                assert!(play.next_frame().unwrap().unwrap().cursors[0].2);
                play.pointer.idle_since.is_some()
            };
            assert!(!round(&mut play, &[]));
            // Home is in the engine's any-key table.
            assert!(round(&mut play, &[0x24]));
            yuris_desktop::testing::hold_keys(&[]);
        });
    }

    #[test]
    fn input_key_0_keeps_the_any_key_state_for_the_cursor() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"Frozen keys", true, 481).unwrap();
            play.script_version(481);
            let native = &play.views[0].as_ref().unwrap().native;
            yuris_desktop::testing::set_active(native, true);
            native.set_mouse_position((10, 10)).unwrap();
            let round = |play: &mut Play, keys: &[u8]| {
                yuris_desktop::testing::hold_keys(keys);
                assert!(play.next_frame().unwrap().unwrap().cursors[0].2);
                play.pointer.idle_since.is_some()
            };
            let restart = |play: &mut Play| {
                run(play, b"MOUSE", &[("MODE", 2)]).unwrap();
                run(play, b"MOUSE", &[("MODE", 1)]).unwrap();
            };
            // Enter is down when the script turns the keyboard off.
            assert!(round(&mut play, &[0x0d]));
            run(&mut play, b"INPUT", &[("KEY", 0)]).unwrap();
            restart(&mut play);
            assert!(round(&mut play, &[]));
            // No key is down when it turns the keyboard off.
            run(&mut play, b"INPUT", &[("KEY", 1)]).unwrap();
            round(&mut play, &[]);
            run(&mut play, b"INPUT", &[("KEY", 0)]).unwrap();
            restart(&mut play);
            assert!(!round(&mut play, &[0x0d]));
            yuris_desktop::testing::hold_keys(&[]);
        });
    }

    #[test]
    fn leaving_the_window_shows_the_cursor_only_while_the_interval_runs() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play =
                Play::new(Options::default(), (320, 200), b"Cursor exit", true, 481).unwrap();
            play.script_version(481);
            yuris_desktop::testing::set_active(&play.views[0].as_ref().unwrap().native, true);
            yuris_desktop::testing::hold_keys(&[]);
            let round = |play: &mut Play, at| {
                let native = &play.views[0].as_ref().unwrap().native;
                native.set_mouse_position(at).unwrap();
                play.next_frame().unwrap().unwrap();
                play.pointer.hidden
            };
            run(&mut play, b"INPUT", &[("MOUSE", 0)]).unwrap();
            assert!(round(&mut play, (10, 10)));
            assert!(round(&mut play, (-10, 10)));
            assert!(round(&mut play, (10, 10)));
        });
    }

    #[test]
    fn a_hidden_window_has_no_cursor_and_mode_1_shows_it_again_outside() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = play_on_hidden_desktop(555, "YU-RIS cursor rounds");
            let round = |play: &mut Play, at| {
                let native = &play.views[0].as_ref().unwrap().native;
                native.set_mouse_position(at).unwrap();
                play.next_frame().unwrap().unwrap().cursors[0].2
            };
            assert!(round(&mut play, (10, 10)));
            play.pointer.hidden = true;
            play.pointer.mode = 1;
            play.pointer.timeout_ms = u32::MAX;
            assert!(round(&mut play, (10, 10)));
            assert!(play.pointer.hidden);
            assert!(!round(&mut play, (-10, 10)));
            assert!(!play.pointer.hidden);
            run(&mut play, b"WINDOW", &[("E", 0)]).unwrap();
            assert!(!round(&mut play, (10, 10)));
        });
    }

    #[test]
    fn window_operands_reach_the_native_window() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = play_on_hidden_desktop(555, "YU-RIS operands");
            for (mode, stored) in [(0, 0), (256, 0), (1, 1), (255, -1)] {
                run(&mut play, b"WINDOW", &[("MINMODE", mode)]).unwrap();
                assert_eq!(play.views[0].as_ref().unwrap().min_mode, stored, "{mode}");
            }
            run(&mut play, b"WINDOW", &[("SX", 300), ("SY", 100)]).unwrap();
            let native = &play.views[0].as_ref().unwrap().native;
            let sized = yuris_desktop::testing::size_by_right_edge(native, 600);
            assert_eq!(sized, (600, 200));
            let caption = |play: &mut Play, text: &[u8]| {
                let command = VisualCommand {
                    name: b"WINDOW",
                    operands: vec![VisualOperand::new(
                        b"CAPTION",
                        VisualResult::Text(text.to_vec()),
                    )],
                };
                play.window(
                    Site {
                        script: 0,
                        offset: 0,
                        line: 0,
                        opcode: 0,
                    },
                    &command,
                )
                .unwrap();
                play.views[0].as_ref().unwrap().native.visible()
            };
            // CAPTION shows a window again unless E hid it.
            run(&mut play, b"WINDOW", &[("E", 0)]).unwrap();
            assert!(!caption(&mut play, b"hidden"));
            run(&mut play, b"WINDOW", &[("E", 1)]).unwrap();
            play.views[0].as_ref().unwrap().native.show(false);
            assert!(caption(&mut play, b"shown"));
            let native = &play.views[0].as_ref().unwrap().native;
            play.run_in_background = false;
            yuris_desktop::testing::press_caption_before(native, 5000);
            assert!((5000..8000).contains(&play.take_caption_pause_ms()));
            assert_eq!(play.take_caption_pause_ms(), 0);
        });
    }

    #[test]
    fn onmouse_outside_the_window_needs_both_coordinates() {
        yuris_desktop::testing::on_hidden_desktop(move || {
            let mut play = Play::new(Options::default(), (320, 200), b"Hit", false, 0).unwrap();
            let layer = play.graphics.scene.get_mut("hit", 0, true);
            let layer = layer.unwrap().unwrap();
            layer.bitmap = Some(yuris_host::Bitmap::solid(2, 2, [1, 2, 3, 255]).unwrap());
            let hit = |play: &Play, operands: &[&'static str]| {
                let mut all = vec![VisualOperand::new(
                    b"ID",
                    VisualResult::Text(b"hit".to_vec()),
                )];
                for name in operands {
                    all.push(VisualOperand::new(
                        name.as_bytes(),
                        VisualResult::Integer(0),
                    ));
                }
                let command = VisualCommand {
                    name: b"CGINFO",
                    operands: all,
                };
                match play.hit(&command).unwrap() {
                    VisualResult::Integer(value) => value,
                    _ => unreachable!(),
                }
            };
            play.cursors[0] = (1, 1, false);
            for operands in [[].as_slice(), &["SET"], &["SET2"]] {
                assert_eq!(hit(&play, operands), -1, "{operands:?}");
            }
            assert_eq!(hit(&play, &["SET", "SET2"]), 0x10203);
            play.cursors[0].2 = true;
            assert_eq!(hit(&play, &[]), 0x10203);
        });
    }
}
