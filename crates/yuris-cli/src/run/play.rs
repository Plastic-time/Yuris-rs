use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use yuris_core::vm::{InputFrame, Limits, Site, Time, VisualCommand, VisualResult};
use yuris_desktop::{FrameClock, Viewport, Window, keyboard, messages, system_time};
use yuris_host::dimensions;

use super::render::add_font_substitute;
use super::render::graphics::{Graphics, command_id, decode_text, id, int, number, raw};
use super::{Assets, Output, execute};
use crate::Result;

#[derive(Default)]
pub(super) struct Options {
    substitutes: BTreeMap<String, String>,
}

pub(crate) fn play_game(game: &Path, args: &[OsString]) -> Result<()> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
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
    enabled: bool,
    z: i64,
    close_mode: i64,
    max_mode: i64,
    min_mode: i64,
}

impl View {
    fn open(caption: &[u8], size: (u32, u32), secondary: Option<usize>) -> io::Result<Self> {
        let native = Window::open(&decode_text(caption)?, size)?;
        Ok(Self {
            native,
            secondary_size: secondary.map(|_| size),
            root: secondary.map_or_else(String::new, |index| format!(":/w{index}/")),
            caption: caption.to_vec(),
            enabled: true,
            z: 0,
            close_mode: 1,
            max_mode: 1,
            min_mode: 1,
        })
    }

    fn logical(&self, main_size: (i64, i64)) -> (u32, u32) {
        self.secondary_size
            .unwrap_or((main_size.0 as u32, main_size.1 as u32))
    }

    fn viewport(&self, logical: (u32, u32)) -> io::Result<Option<Viewport>> {
        Ok(Viewport::fit(logical, self.native.client_size()?))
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

struct Pointer {
    mode: i64,
    timeout_ms: i64,
    respond_to_move: bool,
    respond_to_click: bool,
    respond_to_wheel: bool,
    last_keyboard: Option<i64>,
}

impl Default for Pointer {
    fn default() -> Self {
        Self {
            mode: 2,
            timeout_ms: 2500,
            respond_to_move: true,
            respond_to_click: true,
            respond_to_wheel: true,
            last_keyboard: None,
        }
    }
}

impl Pointer {
    fn hidden(
        &mut self,
        now: i64,
        moved: bool,
        clicked: bool,
        wheel: bool,
        keyboard: bool,
    ) -> bool {
        if keyboard {
            self.last_keyboard = Some(now);
        }
        if (self.respond_to_move && moved)
            || (self.respond_to_click && clicked)
            || (self.respond_to_wheel && wheel)
        {
            self.last_keyboard = None;
        }
        self.mode == 0
            || self.mode == 1
                && self
                    .last_keyboard
                    .is_some_and(|key_time| now.saturating_sub(key_time) >= self.timeout_ms)
    }
}

pub(super) struct Play {
    pub(super) graphics: Graphics,
    views: [Option<View>; 4],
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
    accept_mouse: bool,
    pointer: Pointer,
}

impl Play {
    pub(super) fn new(
        options: Options,
        size: (i64, i64),
        caption: &[u8],
        visible: bool,
    ) -> io::Result<Self> {
        let caption = if caption.is_empty() {
            b"YU-RIS"
        } else {
            caption
        };
        let view = View::open(caption, dimensions(size.0, size.1)?, None)?;
        view.native.show(visible);
        let start = Instant::now();
        Ok(Self {
            graphics: Graphics::new(size, options.substitutes)?,
            views: [Some(view), None, None, None],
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
            accept_mouse: true,
            pointer: Pointer::default(),
        })
    }

    pub(super) fn script_version(&mut self, version: u32) {
        self.graphics.script_version(version);
    }

    pub(super) fn poll(&mut self) -> io::Result<Option<Time>> {
        self.pump()?;
        if !self.run_in_background && !self.active() && !self.close_requested && !self.closed {
            let paused_at = Instant::now();
            while !self.active() && !self.close_requested && !self.closed {
                std::thread::sleep(Duration::from_millis(16));
                self.pump()?;
            }
            self.paused += paused_at.elapsed();
            self.clock = FrameClock::new(Instant::now());
        }
        let elapsed = self.start.elapsed();
        Ok((!self.closed).then(|| Time {
            elapsed_ms: milliseconds(elapsed),
            game_ms: milliseconds(elapsed.saturating_sub(self.paused)),
            system_ms: system_time(),
        }))
    }

    fn active(&self) -> bool {
        self.views.iter().flatten().any(|view| view.native.active())
    }

    fn pump(&mut self) -> io::Result<()> {
        if !messages() {
            self.closed = true;
        }
        for (index, slot) in self.views.iter_mut().enumerate() {
            let Some(view) = slot.as_ref() else { continue };
            if !view.native.take_close() {
                continue;
            }
            match view.close_mode {
                0 => self.close_requested = true,
                1 => {
                    if view
                        .native
                        .dialog("アプリケーションを終了しますか？", "終了確認", 4)
                        == 6
                    {
                        self.closed = true;
                    }
                }
                2 => self.closed = true,
                3 if index != 0 => *slot = None,
                _ => return Err(io::Error::other("invalid WINDOW CLOSEMODE")),
            }
        }
        Ok(())
    }

    pub(super) fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
        if self.dirty {
            for view in self
                .views
                .iter()
                .flatten()
                .filter(|view| view.native.visible())
            {
                let logical = view.logical(self.graphics.size);
                let frame = self.graphics.scene.frame(
                    &view.root,
                    (i64::from(logical.0), i64::from(logical.1)),
                    [0, 0, 0, 255],
                )?;
                view.native.present(logical, frame.as_raw())?;
            }
            self.dirty = false;
        }
        let now = Instant::now();
        std::thread::sleep(self.clock.next(now).saturating_duration_since(now));
        let Some(time) = self.poll()? else {
            return Ok(None);
        };
        let mut keys = [false; 256];
        let mut key_pressed = None;
        let mut mouse_pressed = None;
        let mut maximize_requested = None;
        let mut minimize_requested = None;
        let mut moved = false;
        for (index, slot) in self.views.iter().enumerate() {
            let Some(view) = slot.as_ref() else {
                self.cursors[index] = (0, 0, false);
                continue;
            };
            let point = view.native.mouse_position()?;
            let logical = view.logical(self.graphics.size);
            let ((x, y), inside) = view
                .viewport(logical)?
                .map_or(((0, 0), false), |viewport| viewport.point(point, logical));
            let cursor = (
                x,
                y,
                inside && view.native.visible() && !view.native.minimized(),
            );
            let previous = std::mem::replace(&mut self.cursors[index], cursor);
            let wheel = view.native.take_wheel();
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
                    keys[8..].copy_from_slice(&state[8..]);
                    key_pressed = last_key;
                }
                if self.accept_mouse {
                    moved = cursor.2 && cursor != previous;
                    let held = view.native.buttons();
                    for button in [1usize, 2, 4] {
                        keys[button] = (inside && state[button]) || (held & button as u8) != 0;
                    }
                    keys[5] = wheel > 0;
                    keys[6] = wheel < 0;
                    mouse_pressed = last_button.filter(|_| inside);
                }
            }
        }
        let hide = self.pointer.hidden(
            time.elapsed_ms,
            moved,
            mouse_pressed.is_some(),
            keys[5] || keys[6],
            key_pressed.is_some(),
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
            cursors: self.cursors,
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
                self.accept_keyboard = flag(command, b"KEY").unwrap_or(self.accept_keyboard);
                self.accept_mouse = flag(command, b"MOUSE").unwrap_or(self.accept_mouse);
                let used: &[&[u8]] = if flag(command, b"PAD").unwrap_or(false) {
                    &[b"KEY", b"MOUSE"]
                } else {
                    &[b"KEY", b"MOUSE", b"PAD"]
                };
                self.graphics.unused(site, command, used);
                Ok(())
            }
            b"MOUSE" => self.mouse(site, command),
            b"SYSTEM" => {
                self.set_canvas(0, int(command, b"SX"), int(command, b"SY"))?;
                if self.views[0]
                    .as_ref()
                    .is_some_and(|view| view.native.active())
                {
                    self.run_in_background =
                        flag(command, b"BACKGROUNDEXEC").unwrap_or(self.run_in_background);
                }
                if let Some(allow) = flag(command, b"SCREENSAVER") {
                    for view in self.views.iter().flatten() {
                        view.native.allow_screensaver(allow);
                    }
                }
                self.graphics.unused(
                    site,
                    command,
                    &[b"SX", b"SY", b"BACKGROUNDEXEC", b"SCREENSAVER"],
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
            if !(0..=2).contains(&mode) {
                return Err(io::Error::other("MOUSE MODE must be 0 through 2"));
            }
            self.pointer.mode = mode;
        }
        if let Some(timeout) = int(command, b"TIME") {
            self.pointer.timeout_ms = timeout.max(0);
        }
        if let Some(enabled) = flag(command, b"MOVE") {
            self.pointer.respond_to_move = enabled;
        }
        if let Some(enabled) = flag(command, b"CLICK") {
            self.pointer.respond_to_click = enabled;
        }
        if let Some(enabled) = flag(command, b"WHEEL") {
            self.pointer.respond_to_wheel = enabled;
        }
        if let Some(shape) = int(command, b"CURSOR") {
            let shape = usize::try_from(shape).map_err(io::Error::other)?;
            for view in self.views.iter().flatten() {
                view.native.set_cursor_shape(shape)?;
            }
        }
        if int(command, b"X").is_some() || int(command, b"Y").is_some() {
            let view = self.views[0]
                .as_ref()
                .ok_or_else(|| io::Error::other("MOUSE requires a main window"))?;
            let logical = view.logical(self.graphics.size);
            if view.native.active()
                && let Some(port) = view.viewport(logical)?
            {
                let (x, y, _) = self.cursors[0];
                let at = (
                    int(command, b"X").unwrap_or(x),
                    int(command, b"Y").unwrap_or(y),
                );
                view.native
                    .set_mouse_position(port.client_point(at, logical))?;
            }
        }
        self.graphics.unused(
            site,
            command,
            &[
                b"MODE", b"TIME", b"CLICK", b"WHEEL", b"MOVE", b"CURSOR", b"X", b"Y",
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
        } else {
            view.secondary_size = Some(logical);
        }
        Ok(())
    }

    fn window(&mut self, site: Site, command: &VisualCommand<'_>) -> io::Result<()> {
        let index = window_index(command)?;
        let caption = raw(command, b"CAPTION");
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
        let main = before
            .first()
            .and_then(Option::as_ref)
            .map(|view| &view.native);
        let was_visible = view.native.visible();

        if let Some(caption) = caption.filter(|&caption| caption != view.caption) {
            view.native.set_caption(&decode_text(caption)?)?;
            view.caption = caption.to_vec();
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
                .move_to((coordinate(command, b"X", x)?, coordinate(command, b"Y", y)?))?;
        }
        if let Some(order) = int(command, b"Z").filter(|&order| order != view.z) {
            view.native.set_order(order, main)?;
            view.z = order;
        }
        if let Some(mode) = int(command, b"CLOSEMODE") {
            if !(0..=3).contains(&mode) || (mode == 3 && index == 0) {
                return Err(io::Error::other("invalid WINDOW CLOSEMODE for this window"));
            }
            view.close_mode = mode;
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
        if let Some(enabled) = flag(command, b"FULLSCREENBUTTON") {
            view.native.set_maximize_button(enabled)?;
        }
        if let Some(count) = int(command, b"FLASH") {
            let count = u32::try_from(count).map_err(io::Error::other)?;
            let interval =
                u32::try_from(int(command, b"FLASHTIME").unwrap_or(0)).map_err(io::Error::other)?;
            view.native.flash(count, interval);
        }
        if let Some(enabled) = int(command, b"FULLSCREEN") {
            if !(0..=1).contains(&enabled) {
                return Err(io::Error::other("WINDOW FULLSCREEN must be 0 or 1"));
            }
            view.native.set_fullscreen(enabled == 1)?;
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
        if let Some(enabled) = flag(command, b"E") {
            view.enabled = enabled;
            view.native.show(enabled);
        } else if caption.is_some() && view.enabled && !view.native.visible() {
            view.native.show(true);
        }
        if flag(command, b"ACTIVE") == Some(true) {
            view.native.activate();
        }
        self.dirty |= !was_visible && view.native.visible();
        self.graphics.unused(
            site,
            command,
            &[
                b"NO",
                b"CAPTION",
                b"E",
                b"X",
                b"Y",
                b"Z",
                b"SX",
                b"SY",
                b"WSX",
                b"WSY",
                b"CGID",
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
            ],
        );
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
                        b"YESNOCANCEL",
                        b"YESNO",
                        b"OKCANCEL",
                        b"INPUT",
                        b"LETSTR",
                        b"DEFBUTTON",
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
        let fields: Vec<_> = command
            .operands
            .iter()
            .filter(|operand| !matches!(operand.name, b"NO" | b"LET"))
            .collect();
        let [field] = fields.as_slice() else {
            return Err(io::Error::other(
                "WINDOWINFO requires exactly one query field",
            ));
        };
        if field.name == b"CAPTION" {
            return Ok(VisualResult::Text(
                view.map_or_else(Vec::new, |view| view.caption.clone()),
            ));
        }
        let Some(view) = view else {
            return Ok(VisualResult::Integer(0));
        };
        let number = match field.name {
            b"EXIST" => 1,
            b"E" => i64::from(view.enabled),
            b"ACTIVE" => i64::from(view.native.active()),
            b"X" => i64::from(view.native.position()?.0),
            b"Y" => i64::from(view.native.position()?.1),
            b"Z" => view.z,
            b"SX" => i64::from(view.logical(self.graphics.size).0),
            b"SY" => i64::from(view.logical(self.graphics.size).1),
            b"WSX" => i64::from(view.native.client_size()?.0),
            b"WSY" => i64::from(view.native.client_size()?.1),
            b"DISPLAYNO" => view.native.display_number()?,
            b"FULLSCREEN" => i64::from(view.native.fullscreen()),
            b"FULLSCREEN2" => i64::from(view.native.maximized()),
            b"MINIMIZE" => i64::from(view.native.minimized()),
            b"MAXMODE" => view.max_mode,
            b"MINMODE" => view.min_mode,
            b"CLOSEMODE" => view.close_mode,
            _ => {
                return Err(io::Error::other(format!(
                    "unsupported WINDOWINFO {}",
                    field.name.escape_ascii()
                )));
            }
        };
        Ok(VisualResult::Integer(number))
    }

    fn hit(&self, command: &VisualCommand<'_>) -> io::Result<VisualResult> {
        let id = command_id(command)?;
        let (name, number) = self.graphics.layer_key(&id, number(command));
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
                name,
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

    fn dialog(&self, command: &VisualCommand<'_>) -> io::Result<VisualResult> {
        let view = self.views[0]
            .as_ref()
            .ok_or_else(|| io::Error::other("DIALOG requires a main window"))?;
        let text = decode_text(raw(command, b"STR").unwrap_or_default())?;
        let caption = decode_text(raw(command, b"CAPTION").unwrap_or(&view.caption))?;
        let buttons = [
            (b"YESNOCANCEL".as_slice(), 3),
            (b"YESNO", 4),
            (b"OKCANCEL", 1),
        ]
        .into_iter()
        .find(|(name, _)| flag(command, name) == Some(true))
        .map_or(0, |(_, buttons)| buttons);
        if flag(command, b"INPUT") == Some(true) || command.operand(b"LETSTR").is_some() {
            return Err(io::Error::other("DIALOG text entry is unsupported"));
        }
        let default = int(command, b"DEFBUTTON").unwrap_or(1);
        let last = match buttons {
            3 => 3,
            1 | 4 => 2,
            _ => 1,
        };
        let flags = buttons | ((default.clamp(1, last) as u32 - 1) << 8);
        let result = match view.native.dialog(&text, &caption, flags) {
            1 | 6 => 1,
            7 => 2,
            2 if buttons == 3 => 3,
            2 => 2,
            _ => return Err(io::Error::last_os_error()),
        };
        Ok(VisualResult::Integer(result))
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

fn coordinate(command: &VisualCommand<'_>, name: &[u8], current: i32) -> io::Result<i32> {
    i32::try_from(int(command, name).unwrap_or(i64::from(current))).map_err(io::Error::other)
}

fn milliseconds(duration: Duration) -> i64 {
    duration.as_millis().min(i64::MAX as u128) as i64
}

#[cfg(test)]
mod tests {
    use super::{Assets, Options, Play, Pointer, Site, View, VisualCommand};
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
    fn canvas_commands_update_the_draw_size_and_layer_query() {
        let mut play = Play::new(Options::default(), (320, 200), b"Canvas test", false).unwrap();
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
        let size = |name: &[u8], field: &[u8]| play.graphics.layer_query(name, 0, field).unwrap();
        assert_eq!(
            [size(b":/W1/set/", b"SX"), size(b":/W1/set/", b"SY")],
            [410, 300]
        );
        assert_eq!([size(b"scene/", b"SX"), size(b"scene/", b"SY")], [640, 450]);
        assert!(run(&mut play, b"WINDOW", &[("SX", 0)]).is_err());
        assert!(run(&mut play, b"SYSTEM", &[("SX", 0)]).is_err());
        assert_eq!(play.graphics.size, (640, 450));
    }

    // Shown windows live on a desktop nobody switches to.
    fn play_on_hidden_desktop(version: u32, caption: &str) -> Play {
        yuris_desktop::testing::use_hidden_desktop();
        let mut play = Play::new(
            Options::default(),
            (320, 200),
            format!("{caption} 1").as_bytes(),
            true,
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
    }

    #[test]
    fn minimize_and_maximize_follow_the_engine_version() {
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
    }

    #[test]
    fn windowinfo_reports_the_canvas_of_its_own_window() {
        let mut play = Play::new(Options::default(), (320, 200), b"Info test", false).unwrap();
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
    }

    #[test]
    fn cursor_timeout_uses_keyboard_and_only_enabled_mouse_activity() {
        let mut pointer = Pointer {
            mode: 1,
            timeout_ms: 25,
            respond_to_click: false,
            ..Pointer::default()
        };
        assert!(!pointer.hidden(100, false, false, false, false));
        assert!(!pointer.hidden(200, false, false, false, true));
        assert!(!pointer.hidden(224, false, false, false, false));
        assert!(pointer.hidden(225, false, true, false, false));
        assert!(!pointer.hidden(226, false, false, true, false));
        pointer.mode = 0;
        assert!(pointer.hidden(227, true, false, false, false));
        pointer.mode = 2;
        assert!(!pointer.hidden(228, false, false, false, true));
    }
}
