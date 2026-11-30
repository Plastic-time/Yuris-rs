use std::io;

use yuris_core::vm::{NativeTextState, VisualCommand};
use yuris_host::{Bitmap, Scene};

use crate::run::text_font::{BuiltinGlyphStyle, FontState};

use super::graphics::{id, int, raw};

const LIMIT: usize = 0x1ffe;
const CLOSING: [[u8; 2]; 23] = [
    [0x81, 0x6a],
    [0x81, 0x78],
    [0x81, 0x76],
    [0x81, 0x41],
    [0x81, 0x42],
    [0x83, 0x62],
    [0x83, 0x87],
    [0x83, 0x85],
    [0x83, 0x83],
    [0x83, 0x48],
    [0x83, 0x46],
    [0x83, 0x44],
    [0x83, 0x42],
    [0x83, 0x40],
    [0x82, 0xc1],
    [0x82, 0xe5],
    [0x82, 0xe3],
    [0x82, 0xe1],
    [0x82, 0xa7],
    [0x82, 0xa5],
    [0x82, 0xa3],
    [0x82, 0xa1],
    [0x82, 0x9f],
];

#[derive(Debug, Eq, PartialEq)]
enum Placement {
    Draw,
    Pair,
    Skip,
}

#[derive(Clone, Copy)]
struct Entry {
    flag: u8,
    style: BuiltinGlyphStyle,
    wait: u16,
}

pub(in crate::run) struct TextWindow {
    state: Option<NativeTextState>,
    version: u32,
    target: Option<(String, i64)>,
    text: Vec<u8>,
    entries: Vec<Entry>,
    byte: usize,
    flag: usize,
    pen: (i32, i32),
    wait: i32,
    clock: Option<i64>,
    pending: bool,
    waiting: bool,
    fast: bool,
    clear_armed: bool,
}

impl TextWindow {
    pub(in crate::run) fn new() -> Self {
        Self {
            state: None,
            version: 0,
            target: None,
            text: Vec::new(),
            entries: Vec::new(),
            byte: 0,
            flag: 0,
            pen: (0, 0),
            wait: 0,
            clock: None,
            pending: false,
            waiting: false,
            fast: false,
            clear_armed: false,
        }
    }

    pub(in crate::run) fn script_version(&mut self, version: u32, state: NativeTextState) {
        *self = Self::new();
        self.version = version;
        self.state = Some(state);
    }

    pub(in crate::run) fn pending(&self) -> bool {
        self.pending
            && self.version != 555
            && self
                .state
                .as_ref()
                .is_some_and(|state| state.output_mode() == 1)
    }

    pub(in crate::run) fn waiting(&self) -> bool {
        self.pending()
            && self.waiting
            && self
                .entries
                .get(self.flag)
                .is_some_and(|entry| entry.flag == b'C')
    }

    pub(in crate::run) fn word(&mut self, text: &[u8], fonts: &FontState) -> io::Result<()> {
        if self.version == 555 {
            return Ok(());
        }
        if text.len() > LIMIT.saturating_sub(self.text.len())
            || text.len() > LIMIT.saturating_sub(self.entries.len())
        {
            return Err(invalid("native text stream exceeds 0x1ffe bytes"));
        }
        self.text
            .try_reserve(text.len())
            .map_err(io::Error::other)?;
        self.entries
            .try_reserve(text.len())
            .map_err(io::Error::other)?;
        let style = fonts.builtin_style();
        self.text.extend_from_slice(text);
        let mut byte = 0;
        while byte < text.len() {
            let double = lead(text[byte]);
            self.entries.push(Entry {
                flag: if double { b'2' } else { b'1' },
                style,
                wait: (if double { self.wait } else { self.wait / 2 }) as u16,
            });
            byte += if double { 2 } else { 1 };
        }
        Ok(())
    }

    pub(in crate::run) fn command(
        &mut self,
        command: &VisualCommand<'_>,
        scene: &Scene,
        fonts: &FontState,
    ) -> io::Result<Vec<&'static [u8]>> {
        if command.name == b"RETURNCODE" {
            self.finish(fonts)?;
            return Ok(Vec::new());
        }
        if let Some(bytes) = raw(command, b"ID") {
            let name = id(bytes)?;
            if scene.get(&name, 0).is_none() {
                return Err(invalid("TEXT ID refers to an absent CG layer"));
            }
            self.target = Some((name, 0));
        }
        if let Some(wait) = int(command, b"WAIT") {
            self.wait = wait as i32;
        }
        let state = self
            .state
            .as_mut()
            .ok_or_else(|| invalid("native text state has no script version"))?;
        let actions = if self.version == 247 {
            state.apply_247(command)
        } else {
            state.apply(command)
        };
        for &flag in actions.controls() {
            self.push(flag, fonts.builtin_style())?;
        }
        if actions.clear {
            if self.version != 247 {
                self.clear_armed = true;
            }
            self.clear_if_armed();
        }
        if actions.suspend {
            self.pending = true;
        }
        Ok(vec![
            b"ID",
            b"OUTPUTMODE",
            b"WAIT",
            b"CLICKBUTTON",
            b"CLICKBUTTON2",
            b"CLICKBUTTON3",
            b"CLICKBUTTON4",
            b"SKIPBUTTON",
            b"SKIPBUTTON2",
            b"SKIPBUTTON3",
            b"SKIPBUTTON4",
            b"RETURN",
            b"PAGE",
            b"CLICKRETURN",
            b"CLICKPAGE",
            b"CLICK",
            b"CLEAR",
            b"AUTORETURN",
            b"AUTOPAGE",
            b"AUTOCLICK",
        ])
    }

    fn push(&mut self, flag: u8, style: BuiltinGlyphStyle) -> io::Result<()> {
        if self.entries.len() > LIMIT {
            return Err(invalid("native text flag stream exceeds 0x1fff bytes"));
        }
        self.entries.try_reserve(1).map_err(io::Error::other)?;
        self.entries.push(Entry {
            flag,
            style,
            wait: 0,
        });
        Ok(())
    }

    fn finish(&mut self, fonts: &FontState) -> io::Result<()> {
        if self.version == 555 {
            return Ok(());
        }
        let state = self
            .state
            .as_ref()
            .ok_or_else(|| invalid("native text state has no script version"))?;
        let mode = state.output_mode();
        let actions = state.returncode();
        let saved = fonts.builtin_style();
        let mut empty = saved;
        empty.size = (0, 0);
        for &flag in actions.controls() {
            self.push(flag, if flag == b'R' { saved } else { empty })?;
        }
        self.push(b'E', empty)?;
        self.clear_armed |= mode == 0;
        self.pending = true;
        Ok(())
    }

    fn clear_if_armed(&mut self) {
        if self.clear_armed {
            self.text.clear();
            self.entries.clear();
            self.byte = 0;
            self.flag = 0;
            self.clock = None;
            self.pending = false;
            self.clear_armed = false;
        }
    }

    /// 0 is ready, 1 waits a frame, 2 waits for a click, and 3 waits for a
    /// layer to draw on.
    pub(in crate::run) fn step(
        &mut self,
        scene: &mut Scene,
        fonts: &mut FontState,
        clock_ms: i64,
        clicked: bool,
        skip: bool,
    ) -> io::Result<u8> {
        if !self.pending {
            return Ok(0);
        }
        if self
            .state
            .as_ref()
            .is_none_or(|state| state.output_mode() != 1)
        {
            self.clear_if_armed();
            self.pending = false;
            return Ok(0);
        }
        let Some((name, number)) = &self.target else {
            return Ok(3);
        };
        let Some(layer) = scene.get_mut(name, *number, false)? else {
            return Ok(3);
        };
        let Some(bitmap) = &mut layer.bitmap else {
            return Ok(3);
        };
        if self.version == 247 {
            bitmap.open_alpha()?;
        }
        if skip {
            if self.waiting {
                self.waiting = false;
                self.flag += 1;
                self.clock = None;
            } else {
                self.fast = true;
            }
        }
        let mut clock = *self.clock.get_or_insert(clock_ms);
        while let Some(entry) = self.entries.get(self.flag).copied() {
            match entry.flag {
                b'1' | b'2' => {
                    if self.byte != 0 && !self.fast && !skip {
                        let delay = entry.wait as i16 as i32 as u32;
                        if (clock_ms as u32).wrapping_sub(clock as u32) < delay {
                            break;
                        }
                        clock = i64::from((clock as u32).wrapping_add(delay));
                        self.clock = Some(clock);
                    }
                    self.glyph(bitmap, fonts, entry)?;
                }
                b'R' | b'r' => {
                    self.pen.0 = 0;
                    self.pen.1 = self.pen.1.wrapping_add(i32::from(entry.style.size.1));
                }
                b'P' | b'p' => {
                    let alpha = bitmap.has_alpha();
                    for pixel in bitmap.pixels_mut()?.pixels_mut() {
                        pixel.0 = [0, 0, 0, 0];
                    }
                    bitmap.set_alpha(alpha);
                    self.pen = (0, 0);
                }
                b'C' => {
                    self.waiting = true;
                    self.fast = false;
                    break;
                }
                b'E' => (),
                _ => return Err(invalid("invalid native text flag")),
            }
            self.flag += 1;
        }
        if (clicked || skip) && self.flag < self.entries.len() {
            if self.waiting {
                self.waiting = false;
                self.flag += 1;
                self.clock = None;
            } else {
                self.fast = true;
            }
        }
        if self.flag < self.entries.len() {
            return Ok(if self.waiting() { 2 } else { 1 });
        }
        self.fast = false;
        self.clear_armed = true;
        self.clear_if_armed();
        Ok(0)
    }

    fn glyph(
        &mut self,
        bitmap: &mut Bitmap,
        fonts: &mut FontState,
        entry: Entry,
    ) -> io::Result<()> {
        match self.placement(bitmap.size(), entry) {
            Placement::Skip => Ok(()),
            Placement::Draw => self.paint(bitmap, fonts, entry),
            Placement::Pair => {
                self.paint(bitmap, fonts, entry)?;
                self.paint(bitmap, fonts, entry)
            }
        }
    }

    fn placement(&mut self, dimensions: (i64, i64), entry: Entry) -> Placement {
        let (width, height) = dimensions;
        let next_height = self
            .entries
            .get(self.flag + 1)
            .map_or(0, |next| i32::from(next.style.size.1));
        let size = i32::from(if self.version == 247 {
            entry.style.size.1
        } else {
            entry.style.size.0
        });
        if i64::from(self.pen.1.wrapping_add(next_height).wrapping_add(2)) >= height {
            self.byte = self.text.len();
            return Placement::Skip;
        }
        if i64::from(self.pen.0.wrapping_add(size).wrapping_add(2)) >= width {
            return self.newline(i32::from(entry.style.size.1), next_height, height);
        }
        if matches!(self.version, 247 | 290 | 481 | 500) {
            let code = self.code(self.byte);
            if i64::from(
                self.pen
                    .0
                    .wrapping_add(size.wrapping_mul(2))
                    .wrapping_add(2),
            ) >= width
            {
                if entry.flag == b'2' && CLOSING.contains(&code) {
                    return Placement::Draw;
                }
                return self.newline(i32::from(entry.style.size.1), next_height, height);
            }
            let band = if self.version == 247 { 3 } else { 4 };
            if i64::from(
                self.pen
                    .0
                    .wrapping_add(size.wrapping_mul(band))
                    .wrapping_add(2),
            ) >= width
                && entry.flag == b'2'
            {
                if code == [0x81, 0x49]
                    && self
                        .entries
                        .get(self.flag + 2)
                        .is_some_and(|next| next.flag == b'2')
                    && self.code(self.byte + 2) == [0x81, 0x48]
                {
                    return Placement::Pair;
                }
                if [[0x81, 0x69], [0x81, 0x77], [0x81, 0x75]].contains(&code) {
                    // This branch indexes the height array by the body-byte
                    // cursor, rather than by the parallel flag cursor.
                    let current = self
                        .entries
                        .get(self.byte)
                        .map_or(0, |e| i32::from(e.style.size.1));
                    let next = self
                        .entries
                        .get(self.byte + 1)
                        .map_or(0, |e| i32::from(e.style.size.1));
                    return self.newline(current, next, height);
                }
            }
        }
        Placement::Draw
    }

    fn newline(&mut self, current: i32, next: i32, height: i64) -> Placement {
        self.pen.0 = 0;
        self.pen.1 = self.pen.1.wrapping_add(current);
        if i64::from(self.pen.1.wrapping_add(next).wrapping_add(2)) >= height {
            self.byte = self.text.len();
            Placement::Skip
        } else {
            Placement::Draw
        }
    }

    fn code(&self, byte: usize) -> [u8; 2] {
        [
            self.text.get(byte).copied().unwrap_or(0),
            self.text.get(byte + 1).copied().unwrap_or(0),
        ]
    }

    fn paint(
        &mut self,
        bitmap: &mut Bitmap,
        fonts: &mut FontState,
        entry: Entry,
    ) -> io::Result<()> {
        let count = if entry.flag == b'2' { 2 } else { 1 };
        let mut bytes = [0; 2];
        for (index, byte) in bytes.iter_mut().enumerate().take(count) {
            *byte = self.text.get(self.byte + index).copied().unwrap_or(0);
        }
        let advance = fonts.builtin_glyph(
            bitmap,
            &bytes[..count],
            (i64::from(self.pen.0), i64::from(self.pen.1)),
            entry.style,
        )?;
        self.pen.0 = self.pen.0.wrapping_add(advance as i32);
        self.byte = self.byte.saturating_add(count);
        Ok(())
    }
}

fn lead(byte: u8) -> bool {
    matches!(byte, 0x81..=0x9f | 0xe0..=0xfc)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use yuris_core::vm::{VisualOperand, VisualResult};

    fn command(name: &'static [u8], fields: &[(&'static [u8], i64)]) -> VisualCommand<'static> {
        VisualCommand {
            name,
            operands: fields
                .iter()
                .map(|&(key, value)| VisualOperand::new(key, VisualResult::Integer(value)))
                .collect(),
        }
    }

    fn setup(version: u32) -> (TextWindow, FontState, Scene) {
        let mut fonts = FontState::new(BTreeMap::new());
        fonts.script_version(version);
        let mut window = TextWindow::new();
        window.script_version(version, NativeTextState::new(1, 0, 0, 0));
        let mut scene = Scene::default();
        let layer = scene.get_mut("letters", 0, true).unwrap().unwrap();
        layer.bitmap = Some(Bitmap::solid(83, 79, [19, 47, 73, 255]).unwrap());
        window.target = Some(("letters".to_owned(), 0));
        (window, fonts, scene)
    }

    fn text(
        window: &mut TextWindow,
        fonts: &FontState,
        scene: &Scene,
        fields: &[(&'static [u8], i64)],
    ) {
        window
            .command(&command(b"TEXT", fields), scene, fonts)
            .unwrap();
    }

    #[test]
    fn native_return_uses_saved_height_and_page_erases_the_bound_bitmap() {
        for version in [247, 290, 481, 500] {
            let (mut window, mut fonts, mut scene) = setup(version);
            window.pen = (13, 7);
            text(&mut window, &fonts, &scene, &[(b"RETURN", 1)]);
            window.finish(&fonts).unwrap();
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 0, false, false)
                    .unwrap(),
                0
            );
            assert_eq!(window.pen, (0, 27));
            // CLEAR resets the stream, while PAGE changes visible pixels.
            text(&mut window, &fonts, &scene, &[(b"CLEAR", 1)]);
            assert_eq!(window.pen, (0, 27));
            let bitmap = scene.get("letters", 0).unwrap().bitmap.as_ref().unwrap();
            assert_eq!(bitmap.has_alpha(), version == 247);
            text(&mut window, &fonts, &scene, &[(b"CLICKPAGE", 1)]);
            window.finish(&fonts).unwrap();
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 1, false, false)
                    .unwrap(),
                0
            );
            assert_eq!(window.pen, (0, 0));
            let bitmap = scene.get("letters", 0).unwrap().bitmap.as_ref().unwrap();
            assert_eq!(bitmap.has_alpha(), version == 247);
        }
    }

    #[test]
    fn click_suspends_once_and_consumes_the_existing_flag_after_input() {
        let (mut window, mut fonts, mut scene) = setup(481);
        text(&mut window, &fonts, &scene, &[(b"CLICK", 1)]);
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 11, false, false)
                .unwrap(),
            2
        );
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 17, false, false)
                .unwrap(),
            2
        );
        assert_eq!(window.flag, 0);
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 23, true, false)
                .unwrap(),
            0
        );
        assert!(window.entries.is_empty());
        assert!(!window.waiting);
    }

    #[test]
    fn clear_during_a_click_does_not_block_the_replacement_stream() {
        let (mut window, mut fonts, mut scene) = setup(481);
        text(&mut window, &fonts, &scene, &[(b"CLICK", 1)]);
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 0, false, false)
                .unwrap(),
            2
        );
        text(&mut window, &fonts, &scene, &[(b"CLEAR", 1)]);
        text(&mut window, &fonts, &scene, &[(b"RETURN", 1)]);
        window.finish(&fonts).unwrap();
        assert!(!window.waiting());
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 1, false, false)
                .unwrap(),
            0
        );
        assert_eq!(window.pen, (0, 20));
    }

    #[test]
    fn output_mode_uses_a_byte_but_only_one_selects_the_builtin_consumer() {
        for mode in [0, 1, 2, 255, 256, 257, -1] {
            let (mut window, mut fonts, mut scene) = setup(481);
            window.pen = (13, 7);
            text(
                &mut window,
                &fonts,
                &scene,
                &[(b"OUTPUTMODE", mode), (b"RETURN", 1)],
            );
            window.finish(&fonts).unwrap();
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 0, false, false)
                    .unwrap(),
                0
            );
            assert_eq!(window.pen, if mode as i8 == 1 { (0, 27) } else { (13, 7) });
        }
    }

    #[test]
    fn default_mode_needs_an_explicitly_bound_layer_and_never_creates_one() {
        let mut window = TextWindow::new();
        window.script_version(247, NativeTextState::new(1, 1, 1, 1));
        let mut fonts = FontState::new(BTreeMap::new());
        fonts.script_version(247);
        let mut scene = Scene::default();
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 0, false, false)
                .unwrap(),
            0
        );
        window.word(b"A", &fonts).unwrap();
        window.finish(&fonts).unwrap();
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 1, false, false)
                .unwrap(),
            3
        );
        assert_eq!(scene.layers().count(), 0);
    }

    #[test]
    fn a_stream_with_an_end_flag_rejects_more_text_without_underflow() {
        let (mut window, fonts, _) = setup(481);
        window.word(&vec![b'A'; LIMIT], &fonts).unwrap();
        window.finish(&fonts).unwrap();
        assert!(window.word(b"B", &fonts).is_err());
    }

    #[test]
    fn the_text_and_the_flags_have_separate_limits() {
        let (mut window, fonts, _) = setup(481);
        let double = [0x82, 0xa0].repeat(LIMIT / 2);
        window.word(&double, &fonts).unwrap();
        assert!(window.word(b"B", &fonts).is_err());
        // A control takes a flag but no text.
        let (mut window, fonts, _) = setup(481);
        window.push(b'R', fonts.builtin_style()).unwrap();
        assert!(window.word(&vec![b'A'; LIMIT], &fonts).is_err());
        window.word(&vec![b'A'; LIMIT - 1], &fonts).unwrap();
    }

    #[test]
    fn only_an_automatic_return_keeps_the_font_size() {
        let (mut window, fonts, _) = setup(481);
        window.state = Some(NativeTextState::new(1, 1, 1, 1));
        window.finish(&fonts).unwrap();
        let size = fonts.builtin_style().size;
        let saved: Vec<_> = window
            .entries
            .iter()
            .map(|entry| (entry.flag, entry.style.size))
            .collect();
        let empty = (0, 0);
        assert_ne!(size, empty);
        assert_eq!(
            saved,
            [(b'C', empty), (b'R', size), (b'P', empty), (b'E', empty)]
        );
    }

    #[test]
    fn leaving_the_builtin_mode_ends_the_wait_even_without_a_clear() {
        for version in [247, 481] {
            let (mut window, mut fonts, mut scene) = setup(version);
            text(&mut window, &fonts, &scene, &[(b"CLICK", 1)]);
            window.state = Some(NativeTextState::new(0, 0, 0, 0));
            assert!(window.pending);
            let step = window.step(&mut scene, &mut fonts, 0, false, false);
            assert_eq!(step.unwrap(), 0);
            assert!(!window.pending);
            // Nothing armed the clear, so the stream itself stays.
            assert_eq!(window.entries.len(), 1);
        }
    }

    #[test]
    fn skip_passes_a_click_wait_and_goes_on_in_the_same_frame() {
        let (mut window, mut fonts, mut scene) = setup(481);
        text(&mut window, &fonts, &scene, &[(b"CLICK", 1)]);
        let step = window.step(&mut scene, &mut fonts, 0, false, false);
        assert_eq!(step.unwrap(), 2);
        text(&mut window, &fonts, &scene, &[(b"RETURN", 1)]);
        window.finish(&fonts).unwrap();
        let step = window.step(&mut scene, &mut fonts, 1, false, true);
        assert_eq!(step.unwrap(), 0);
        assert_eq!(window.pen, (0, 20));
    }

    #[cfg(windows)]
    #[test]
    fn fast_output_ends_at_a_click_wait_and_at_the_end_of_the_stream() {
        for click in [false, true] {
            let (mut window, mut fonts, mut scene) = setup(481);
            fonts
                .command(&command(b"FONT", &[(b"SX", 17), (b"ANTIALIASING", 0)]))
                .unwrap();
            text(&mut window, &fonts, &scene, &[(b"WAIT", 26)]);
            window.word(b"MM", &fonts).unwrap();
            let mut frame = |window: &mut TextWindow, clock, click| {
                let step = window.step(&mut scene, &mut fonts, clock, click, false);
                (step.unwrap(), window.pen.0)
            };
            let fonts = FontState::new(BTreeMap::new());
            if click {
                window.push(b'C', fonts.builtin_style()).unwrap();
            } else {
                window.finish(&fonts).unwrap();
            }
            window.pending = true;
            // The first frame draws one glyph and takes the click.
            assert_eq!(frame(&mut window, 0, true), (1, 8));
            assert_eq!(frame(&mut window, 1, false).1, 16);
            window.word(b"MM", &fonts).unwrap();
            window.pending = true;
            if click {
                assert_eq!(frame(&mut window, 2, true), (1, 16));
            }
            // Slow again: the delay holds the second glyph back.
            let first = frame(&mut window, 3, false).1;
            assert_eq!(frame(&mut window, 4, false), (1, first), "{click}");
            assert!(first < 32, "{click}");
        }
    }

    #[test]
    fn only_247_measures_the_line_with_the_glyph_height() {
        for (version, pen) in [
            (247, (0, 33)),
            (481, (51, 7)),
            (500, (51, 7)),
            (290, (51, 7)),
        ] {
            let (mut window, fonts, _) = setup(version);
            let mut glyph = entry(&fonts, 8, b'2');
            glyph.style.size = (8, 26);
            window.entries = vec![glyph, entry(&fonts, 8, b'E')];
            window.text = b"\x82\xa0".to_vec();
            window.pen = (51, 7);
            assert_eq!(window.placement((83, 79), glyph), Placement::Draw);
            assert_eq!(window.pen, pen, "{version}");
        }
    }

    fn entry(fonts: &FontState, size: i16, flag: u8) -> Entry {
        let mut style = fonts.builtin_style();
        style.size = (size, size);
        Entry {
            flag,
            style,
            wait: 0,
        }
    }

    #[test]
    fn legacy_layout_distinguishes_the_cell_edge_and_closing_punctuation_band() {
        let (mut window, fonts, _) = setup(247);
        let glyph = entry(&fonts, 17, b'2');
        window.entries = vec![glyph, entry(&fonts, 19, b'E')];
        window.text = b"\x81\x6a".to_vec();
        window.pen = (51, 7);
        // 51+17+2 < 83, but 51+2*17+2 >= 83: a closing
        // parenthesis is allowed in this final band.
        assert_eq!(window.placement((83, 79), glyph), Placement::Draw);
        assert_eq!(window.pen, (51, 7));
        window.text = b"\x82\xa0".to_vec();
        assert_eq!(window.placement((83, 79), glyph), Placement::Draw);
        assert_eq!(window.pen, (0, 24));
        window.pen = (64, 7);
        window.text = b"\x81\x6a".to_vec();
        // Equality at 64+17+2 == 83 wraps even punctuation.
        assert_eq!(window.placement((83, 79), glyph), Placement::Draw);
        assert_eq!(window.pen, (0, 24));
        window.pen = (13, 58);
        assert_eq!(window.placement((83, 79), glyph), Placement::Skip);
        assert_eq!(window.byte, 2);
    }

    #[test]
    fn legacy_opening_wrap_uses_the_native_body_byte_index_in_the_height_array() {
        let (mut window, fonts, _) = setup(247);
        let glyph = entry(&fonts, 17, b'2');
        window.entries = vec![
            entry(&fonts, 11, b'2'),
            glyph,
            entry(&fonts, 23, b'2'),
            entry(&fonts, 19, b'E'),
        ];
        window.text = b"\x82\xa0\x81\x69".to_vec();
        window.flag = 1;
        window.byte = 2;
        window.pen = (41, 7);
        assert_eq!(window.placement((83, 79), glyph), Placement::Draw);
        assert_eq!(window.pen, (0, 30));
    }

    #[test]
    fn legacy_question_exclamation_pair_checks_the_flag_two_positions_ahead() {
        let (mut window, fonts, _) = setup(247);
        let glyph = entry(&fonts, 17, b'2');
        window.entries = vec![glyph, glyph, glyph];
        window.text = b"\x81\x49\x81\x48\x82\xa0".to_vec();
        window.pen = (41, 7);
        assert_eq!(window.placement((83, 79), glyph), Placement::Pair);
        window.entries[2].flag = b'E';
        assert_eq!(window.placement((83, 79), glyph), Placement::Draw);
    }

    #[test]
    fn modern_opening_punctuation_starts_its_band_four_cells_before_the_edge() {
        for (version, pen) in [
            (247, (33, 7)),
            (290, (0, 24)),
            (481, (0, 24)),
            (500, (0, 24)),
        ] {
            let (mut window, fonts, _) = setup(version);
            let glyph = entry(&fonts, 17, b'2');
            window.entries = vec![glyph, entry(&fonts, 19, b'E')];
            window.text = b"\x81\x69".to_vec();
            window.pen = (33, 7);
            assert_eq!(window.placement((101, 89), glyph), Placement::Draw);
            assert_eq!(window.pen, pen);
        }
    }

    #[cfg(windows)]
    #[test]
    fn builtin_text_is_visible_and_wait_uses_per_character_half_intervals() {
        for version in [247, 290, 481, 500] {
            let (mut window, mut fonts, mut scene) = setup(version);
            let size = if version == 247 {
                b"SIZE".as_slice()
            } else {
                b"SX"
            };
            fonts
                .command(&command(b"FONT", &[(size, 17), (b"ANTIALIASING", 0)]))
                .unwrap();
            text(&mut window, &fonts, &scene, &[(b"WAIT", 13)]);
            window.word(b"MM", &fonts).unwrap();
            window.finish(&fonts).unwrap();
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 0, false, false)
                    .unwrap(),
                1
            );
            assert_eq!(window.pen.0, 8);
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 5, false, false)
                    .unwrap(),
                1
            );
            assert_eq!(window.pen.0, 8);
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 6, false, false)
                    .unwrap(),
                0
            );
            assert_eq!(window.pen.0, 16);
            let bitmap = scene
                .get_mut("letters", 0, false)
                .unwrap()
                .unwrap()
                .bitmap
                .as_mut()
                .unwrap();
            assert!(
                bitmap
                    .pixels_mut()
                    .unwrap()
                    .pixels()
                    .any(|p| p[3] != 0 && p.0[..3] != [19, 47, 73])
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn click_enables_fast_output_after_the_parser_but_skip_enables_it_before() {
        for skip in [false, true] {
            let (mut window, mut fonts, mut scene) = setup(481);
            window.state = Some(NativeTextState::new(1, 0, 0, 1));
            fonts
                .command(&command(b"FONT", &[(b"SX", 17), (b"ANTIALIASING", 0)]))
                .unwrap();
            text(&mut window, &fonts, &scene, &[(b"WAIT", 13)]);
            window.word(b"MMM", &fonts).unwrap();
            window.finish(&fonts).unwrap();
            assert_eq!(
                window.step(&mut scene, &mut fonts, 0, !skip, skip).unwrap(),
                1
            );
            assert_eq!(window.pen.0, if skip { 24 } else { 8 });
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 1, false, false)
                    .unwrap(),
                if skip { 0 } else { 2 }
            );
            assert_eq!(window.pen.0, 24);
            if !skip {
                // This click consumes C after parsing it. E is consumed in
                // the following frame, matching the native two-stage loop.
                assert_eq!(
                    window.step(&mut scene, &mut fonts, 2, true, false).unwrap(),
                    1
                );
                assert_eq!(
                    window
                        .step(&mut scene, &mut fonts, 3, false, false)
                        .unwrap(),
                    0
                );
            }
        }
    }

    #[test]
    fn wait_sign_extends_the_saved_word_and_compares_elapsed_uptime_as_unsigned() {
        let (mut window, mut fonts, mut scene) = setup(481);
        let mut glyph = entry(&fonts, 17, b'1');
        glyph.wait = 0xffff;
        window.entries = vec![glyph];
        window.text = b"A".to_vec();
        window.byte = 1;
        window.pending = true;
        window.clock = Some(0);
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 65535, false, false)
                .unwrap(),
            1
        );
        glyph.wait = 13;
        window.entries[0] = glyph;
        window.clock = Some(0xffff_fffa);
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 5, false, false)
                .unwrap(),
            1
        );
    }
    #[test]
    fn text_id_binds_an_existing_bitmap_and_resolves_exact_number_suffixes() {
        for version in [247, 290, 481, 500] {
            let (mut window, fonts, mut scene) = setup(version);
            window.target = None;
            let mut bind = command(b"TEXT", &[]);
            bind.operands.push(VisualOperand::new(
                b"ID",
                VisualResult::Text(b"LETTERS".to_vec()),
            ));
            window.command(&bind, &scene, &fonts).unwrap();
            assert_eq!(window.target, Some(("letters".to_owned(), 0)));
            let mut missing = command(b"TEXT", &[]);
            missing.operands.push(VisualOperand::new(
                b"ID",
                VisualResult::Text(b"absent".to_vec()),
            ));
            assert!(window.command(&missing, &scene, &fonts).is_err());

            let layer = scene.get_mut("numbered", 3, true).unwrap().unwrap();
            layer.bitmap = Some(Bitmap::solid(31, 29, [0, 0, 0, 0]).unwrap());
            let mut numbered = command(b"TEXT", &[]);
            numbered.operands.push(VisualOperand::new(
                b"ID",
                VisualResult::Text(b"numbered.3".to_vec()),
            ));
            window.command(&numbered, &scene, &fonts).unwrap();
            assert_eq!(window.target, Some(("numbered.3".to_owned(), 0)));
        }
    }

    #[test]
    fn text_id_keeps_noncanonical_number_suffixes_as_literal_names() {
        for version in [247, 290] {
            for name in [
                "numbered.03",
                "numbered.+3",
                "letters.0",
                "letters.00",
                "letters.-0",
            ] {
                let (mut window, fonts, mut scene) = setup(version);
                scene.get_mut("numbered", 3, true).unwrap().unwrap().bitmap =
                    Some(Bitmap::solid(1, 1, [0, 0, 0, 255]).unwrap());
                let mut bind = command(b"TEXT", &[]);
                bind.operands.push(VisualOperand::new(
                    b"ID",
                    VisualResult::Text(name.as_bytes().to_vec()),
                ));
                assert!(
                    window.command(&bind, &scene, &fonts).is_err(),
                    "{version} {name}"
                );
                scene.get_mut(name, 0, true).unwrap().unwrap().bitmap =
                    Some(Bitmap::solid(1, 1, [0, 0, 0, 255]).unwrap());
                window.command(&bind, &scene, &fonts).unwrap();
                assert_eq!(window.target, Some((name.to_owned(), 0)));
            }
        }
    }

    #[test]
    fn native_window_limits_and_cp932_flags_have_independent_fixtures() {
        let (mut window, fonts, _) = setup(481);
        window.word(&vec![b'A'; 8190], &fonts).unwrap();
        window.finish(&fonts).unwrap();
        assert_eq!(window.entries.len(), 8191);
        let (mut too_many, fonts, _) = setup(481);
        assert!(too_many.word(&vec![b'A'; 8191], &fonts).is_err());
        let (mut controls, fonts, _) = setup(481);
        for _ in 0..8190 {
            controls.push(b'R', fonts.builtin_style()).unwrap();
        }
        controls.finish(&fonts).unwrap();
        assert!(controls.word(b"A", &fonts).is_err());

        for version in [247, 290, 481, 500] {
            let (mut window, fonts, _) = setup(version);
            let body = b"\x81\x40\x82\xa0\xe0\x40\xef\xf0\xfc";
            window.word(body, &fonts).unwrap();
            assert_eq!(window.text.as_slice(), body);
            assert_eq!(
                window
                    .entries
                    .iter()
                    .map(|e| e.flag)
                    .collect::<Vec<_>>()
                    .as_slice(),
                b"22222"
            );
        }
        let (mut removed, fonts, mut scene) = setup(555);
        removed.word(b"A", &fonts).unwrap();
        removed.finish(&fonts).unwrap();
        assert!(removed.text.is_empty());
        assert!(removed.entries.is_empty());
        assert!(!removed.pending());
        assert_eq!(
            removed
                .step(
                    &mut scene,
                    &mut FontState::new(BTreeMap::new()),
                    0,
                    false,
                    false
                )
                .unwrap(),
            0
        );
    }

    #[test]
    fn text_dispatch_preserves_versioned_control_order_and_clear_arming() {
        for version in [247, 290, 481, 500] {
            let (mut window, fonts, scene) = setup(version);
            window.state = Some(NativeTextState::new(0, 0, 0, 0));
            text(
                &mut window,
                &fonts,
                &scene,
                &[
                    (b"CLICKPAGE", 1),
                    (b"CLICKRETURN", 1),
                    (b"PAGE", 1),
                    (b"RETURN", 1),
                    (b"CLICK", 1),
                ],
            );
            let flags = window.entries.iter().map(|e| e.flag).collect::<Vec<_>>();
            assert_eq!(
                flags.as_slice(),
                if version == 247 { b"RPCrp" } else { b"CRPrp" }
            );

            let (mut window, fonts, scene) = setup(version);
            window.word(b"A", &fonts).unwrap();
            text(&mut window, &fonts, &scene, &[(b"CLEAR", 1)]);
            let expected: &[u8] = if version == 247 { b"A" } else { b"" };
            assert_eq!(window.text.as_slice(), expected);
            assert_eq!(window.entries.len(), usize::from(version == 247));
        }
    }

    #[test]
    fn every_native_kinsoku_table_entry_has_an_independent_case() {
        // The bytes are transcribed from the four observed native tables.
        let closing = [
            [0x81, 0x6a],
            [0x81, 0x78],
            [0x81, 0x76],
            [0x81, 0x41],
            [0x81, 0x42],
            [0x83, 0x62],
            [0x83, 0x87],
            [0x83, 0x85],
            [0x83, 0x83],
            [0x83, 0x48],
            [0x83, 0x46],
            [0x83, 0x44],
            [0x83, 0x42],
            [0x83, 0x40],
            [0x82, 0xc1],
            [0x82, 0xe5],
            [0x82, 0xe3],
            [0x82, 0xe1],
            [0x82, 0xa7],
            [0x82, 0xa5],
            [0x82, 0xa3],
            [0x82, 0xa1],
            [0x82, 0x9f],
        ];
        for version in [247, 290, 481, 500] {
            for code in closing {
                let (mut window, fonts, _) = setup(version);
                let glyph = entry(&fonts, 17, b'2');
                window.entries = vec![glyph, entry(&fonts, 19, b'E')];
                window.text = code.to_vec();
                window.pen = (51, 7);
                assert_eq!(window.placement((83, 79), glyph), Placement::Draw);
                assert_eq!(window.pen, (51, 7), "{version}/{code:?}");
            }
            for code in [[0x81, 0x69], [0x81, 0x77], [0x81, 0x75]] {
                let (mut window, fonts, _) = setup(version);
                let glyph = entry(&fonts, 17, b'2');
                window.entries = vec![glyph, entry(&fonts, 19, b'E')];
                window.text = code.to_vec();
                window.pen = (41, 7);
                assert_eq!(window.placement((83, 79), glyph), Placement::Draw);
                assert_eq!(window.pen, (0, 24), "{version}/{code:?}");
            }
        }
    }

    #[test]
    fn final_band_and_wrapped_bottom_include_the_native_equality() {
        let (mut window, fonts, _) = setup(247);
        let glyph = entry(&fonts, 17, b'2');
        window.entries = vec![glyph, entry(&fonts, 19, b'E')];
        window.text = b"\x82\xa0".to_vec();
        window.pen = (47, 7);
        // 47+2*17+2 == 83, so an ordinary character wraps.
        assert_eq!(window.placement((83, 79), glyph), Placement::Draw);
        assert_eq!(window.pen, (0, 24));
        window.pen = (64, 40);
        // The cell wraps, then 40+17+19+2 == 78 rejects the next row.
        assert_eq!(window.placement((83, 78), glyph), Placement::Skip);
        assert_eq!(window.byte, 2);

        window.entries = vec![
            entry(&fonts, 11, b'2'),
            glyph,
            entry(&fonts, 23, b'2'),
            entry(&fonts, 19, b'E'),
        ];
        window.text = b"\x82\xa0\x81\x69".to_vec();
        window.flag = 1;
        window.byte = 2;
        window.pen = (41, 7);
        // Body indices 2/3 give 7+23+19+2 == 51 < 53. Using flag
        // indices 1/2 would change the pen or reject this row.
        assert_eq!(window.placement((83, 53), glyph), Placement::Draw);
        assert_eq!(window.pen, (0, 30));
    }

    #[test]
    fn automatic_return_saves_height_but_end_does_not_add_a_bottom_margin() {
        for version in [247, 290, 481, 500] {
            let (mut window, mut fonts, mut scene) = setup(version);
            let fields = if version == 247 {
                vec![(b"SIZE".as_slice(), 17)]
            } else {
                vec![(b"SX".as_slice(), 17), (b"SY".as_slice(), 23)]
            };
            fonts.command(&command(b"FONT", &fields)).unwrap();
            window.state = Some(NativeTextState::new(1, 1, 0, 0));
            window.pen = (13, 7);
            window.finish(&fonts).unwrap();
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 0, false, false)
                    .unwrap(),
                0
            );
            assert_eq!(window.pen, if version == 247 { (0, 24) } else { (0, 30) });

            window.state = Some(NativeTextState::new(1, 0, 0, 0));
            window.word(b"A", &fonts).unwrap();
            window.finish(&fonts).unwrap();
            window.pen = (13, 60);
            // E contributes zero saved height: 60+0+2 < 79. A normal
            // character record here would reject the final clipped row.
            assert_eq!(
                window.placement((83, 79), window.entries[0]),
                Placement::Draw
            );
            assert_eq!(window.pen, (13, 60));
            assert_eq!(window.byte, 0);
        }
    }

    #[cfg(windows)]
    fn native_named_font(fonts: &mut FontState, version: u32, size: i64, color: i64) {
        let mut fields = if version == 247 {
            vec![(b"SIZE".as_slice(), size)]
        } else {
            vec![
                (b"SX".as_slice(), size),
                (b"SY".as_slice(), if size == 17 { 23 } else { 29 }),
            ]
        };
        fields.extend([
            (b"COLOR".as_slice(), color),
            (b"ANTIALIASING".as_slice(), 0),
        ]);
        let mut font = command(b"FONT", &fields);
        font.operands.push(VisualOperand::new(
            b"NAME",
            VisualResult::Text(b"MS Gothic".to_vec()),
        ));
        fonts.command(&font).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn distinct_glyphs_and_a_second_batch_use_their_own_body_bytes_and_saved_style() {
        for version in [247, 290, 481, 500] {
            let (mut window, mut fonts, mut scene) = setup(version);
            native_named_font(&mut fonts, version, 17, 0xe18b35);
            window.word(b"MW", &fonts).unwrap();
            native_named_font(&mut fonts, version, 31, 0x13579b);
            let saved = BuiltinGlyphStyle {
                size: if version == 247 { (17, 17) } else { (17, 23) },
                color: 0xe18b35,
                color2: -1,
                grade: 1,
                rotation: 0,
                bold: 0,
                draw_mode: 0,
            };
            let mut expected = Bitmap::solid(83, 79, [19, 47, 73, 255]).unwrap();
            if version == 247 {
                expected.open_alpha().unwrap();
            }
            // Fixed-pitch ASCII advances are trunc(17/2)=8. The expected
            // glyph calls name each byte explicitly and use manual positions.
            fonts
                .builtin_glyph(&mut expected, b"M", (0, 0), saved)
                .unwrap();
            fonts
                .builtin_glyph(&mut expected, b"W", (8, 0), saved)
                .unwrap();
            window.finish(&fonts).unwrap();
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 0, false, false)
                    .unwrap(),
                0
            );
            assert_eq!(window.pen, (16, 0));
            assert_eq!((window.byte, window.flag), (0, 0));
            assert!(window.text.is_empty() && window.entries.is_empty());
            assert!(!window.pending());
            let actual = scene
                .get_mut("letters", 0, false)
                .unwrap()
                .unwrap()
                .bitmap
                .as_mut()
                .unwrap();
            assert!(
                actual.pixels_mut().unwrap().as_raw() == expected.pixels_mut().unwrap().as_raw(),
                "first batch {version}"
            );

            let current = BuiltinGlyphStyle {
                size: if version == 247 { (31, 31) } else { (31, 29) },
                color: 0x13579b,
                color2: -1,
                grade: 1,
                rotation: 0,
                bold: 0,
                draw_mode: 0,
            };
            fonts
                .builtin_glyph(&mut expected, b"H", (16, 0), current)
                .unwrap();
            window.word(b"H", &fonts).unwrap();
            window.finish(&fonts).unwrap();
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 1, false, false)
                    .unwrap(),
                0
            );
            assert_eq!(window.pen, (31, 0));
            let actual = scene
                .get_mut("letters", 0, false)
                .unwrap()
                .unwrap()
                .bitmap
                .as_mut()
                .unwrap();
            assert!(
                actual.pixels_mut().unwrap().as_raw() == expected.pixels_mut().unwrap().as_raw(),
                "second batch {version}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn paired_cp932_glyphs_are_both_painted_and_consume_four_body_bytes() {
        for version in [247, 290, 481, 500] {
            let (mut window, mut fonts, mut scene) = setup(version);
            native_named_font(&mut fonts, version, 17, 0xe18b35);
            let glyph = entry(&fonts, 17, b'2');
            window.entries = vec![glyph, glyph, glyph];
            window.text = b"\x81\x49\x81\x48\x82\xa0".to_vec();
            window.pen = (41, 7);
            let bitmap = scene
                .get_mut("letters", 0, false)
                .unwrap()
                .unwrap()
                .bitmap
                .as_mut()
                .unwrap();
            if version == 247 {
                bitmap.open_alpha().unwrap();
            }
            let mut expected = Bitmap::solid(83, 79, [19, 47, 73, 255]).unwrap();
            if version == 247 {
                expected.open_alpha().unwrap();
            }
            let saved = BuiltinGlyphStyle {
                size: (17, 17),
                color: 0xe18b35,
                color2: -1,
                grade: 1,
                rotation: 0,
                bold: 0,
                draw_mode: 0,
            };
            fonts
                .builtin_glyph(&mut expected, b"\x81\x49", (41, 7), saved)
                .unwrap();
            fonts
                .builtin_glyph(&mut expected, b"\x81\x48", (58, 7), saved)
                .unwrap();
            window.glyph(bitmap, &mut fonts, glyph).unwrap();
            assert_eq!(window.byte, 4);
            assert_eq!(window.pen, (75, 7));
            assert!(
                bitmap.pixels_mut().unwrap().as_raw() == expected.pixels_mut().unwrap().as_raw(),
                "paired glyphs {version}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn delay_accumulates_and_a_click_restarts_it_at_the_next_parser_pass() {
        let (mut window, mut fonts, mut scene) = setup(481);
        native_named_font(&mut fonts, 481, 17, 0xe18b35);
        text(&mut window, &fonts, &scene, &[(b"WAIT", 13)]);
        window.word(b"MMM", &fonts).unwrap();
        window.finish(&fonts).unwrap();
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 0, false, false)
                .unwrap(),
            1
        );
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 12, false, false)
                .unwrap(),
            0
        );
        assert_eq!(window.pen, (24, 0));

        let (mut window, mut fonts, mut scene) = setup(481);
        native_named_font(&mut fonts, 481, 17, 0xe18b35);
        text(&mut window, &fonts, &scene, &[(b"WAIT", 13)]);
        window.word(b"\x82\xa0\x82\xa2", &fonts).unwrap();
        window.finish(&fonts).unwrap();
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 0, false, false)
                .unwrap(),
            1
        );
        assert_eq!(window.pen, (17, 0));
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 12, false, false)
                .unwrap(),
            1
        );
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 13, false, false)
                .unwrap(),
            0
        );
        assert_eq!(window.pen, (34, 0));

        let (mut window, mut fonts, mut scene) = setup(481);
        native_named_font(&mut fonts, 481, 17, 0xe18b35);
        text(&mut window, &fonts, &scene, &[(b"WAIT", 13)]);
        window.word(b"M", &fonts).unwrap();
        window.push(b'C', fonts.builtin_style()).unwrap();
        window.word(b"W", &fonts).unwrap();
        window.finish(&fonts).unwrap();
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 0, false, false)
                .unwrap(),
            2
        );
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 100, true, false)
                .unwrap(),
            1
        );
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 200, false, false)
                .unwrap(),
            1
        );
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 205, false, false)
                .unwrap(),
            1
        );
        assert_eq!(
            window
                .step(&mut scene, &mut fonts, 206, false, false)
                .unwrap(),
            0
        );
        assert_eq!(window.pen, (16, 0));
    }
    #[test]
    fn mode_zero_returncode_discards_its_stream_and_arms_247_clear() {
        for explicit_clear in [false, true] {
            let (mut window, mut fonts, mut scene) = setup(247);
            window.pen = (13, 7);
            text(&mut window, &fonts, &scene, &[(b"OUTPUTMODE", 0)]);
            window.word(b"old", &fonts).unwrap();
            window.finish(&fonts).unwrap();
            assert_eq!(window.text.as_slice(), b"old");
            assert_eq!(window.entries.len(), 4);
            if explicit_clear {
                // Another task may clear before the consumer's next frame.
                // The 247 helper depends on the mode-0 RETURNCODE arm.
                text(&mut window, &fonts, &scene, &[(b"CLEAR", 1)]);
            }
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 11, false, false)
                    .unwrap(),
                0
            );
            assert!(window.text.is_empty(), "explicit_clear={explicit_clear}");
            assert!(window.entries.is_empty(), "explicit_clear={explicit_clear}");
            assert!(!window.pending);
            assert_eq!(window.pen, (13, 7));
            let bitmap = scene
                .get_mut("letters", 0, false)
                .unwrap()
                .unwrap()
                .bitmap
                .as_mut()
                .unwrap();
            assert!(!bitmap.has_alpha());
            assert!(
                bitmap
                    .pixels_mut()
                    .unwrap()
                    .pixels()
                    .all(|p| p.0 == [19, 47, 73, 255])
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn glyph_delay_reaches_its_deadline_across_the_u32_uptime_wrap() {
        for version in [247, 290, 481, 500] {
            let (mut window, mut fonts, mut scene) = setup(version);
            native_named_font(&mut fonts, version, 17, 0xe18b35);
            // A single-byte character saves 26/2 = 13 milliseconds.
            text(&mut window, &fonts, &scene, &[(b"WAIT", 26)]);
            window.word(b"MW", &fonts).unwrap();
            window.finish(&fonts).unwrap();
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 0xffff_fffa, false, false)
                    .unwrap(),
                1
            );
            assert_eq!(window.pen, (8, 0));
            assert_eq!((window.byte, window.flag), (1, 1));
            // From 2^32-6 to 6, twelve ticks elapsed. Tick 7 is the
            // exact thirteen-tick deadline, despite its smaller u32 value.
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 6, false, false)
                    .unwrap(),
                1
            );
            assert_eq!(window.pen, (8, 0));
            assert_eq!((window.byte, window.flag), (1, 1));
            assert_eq!(
                window
                    .step(&mut scene, &mut fonts, 7, false, false)
                    .unwrap(),
                0
            );
            assert_eq!(window.pen, (16, 0));
            assert!(window.text.is_empty() && window.entries.is_empty());
            assert!(!window.pending);
        }
    }

    #[test]
    fn page_erases_nonzero_rgba_pixels_and_preserves_the_native_alpha_flag() {
        for version in [247, 290, 481, 500] {
            for alpha in [false, true] {
                for operand in [b"PAGE".as_slice(), b"CLICKPAGE"] {
                    let (mut window, mut fonts, mut scene) = setup(version);
                    {
                        let bitmap = scene
                            .get_mut("letters", 0, false)
                            .unwrap()
                            .unwrap()
                            .bitmap
                            .as_mut()
                            .unwrap();
                        *bitmap = Bitmap::solid(7, 5, [19, 47, 73, 255]).unwrap();
                        bitmap.pixels_mut().unwrap().get_pixel_mut(2, 3).0 = [201, 31, 117, 113];
                        bitmap.set_alpha(alpha);
                        assert!(
                            bitmap
                                .pixels_mut()
                                .unwrap()
                                .pixels()
                                .all(|p| p.0 != [0, 0, 0, 0])
                        );
                    }
                    window.pen = (13, 7);
                    text(&mut window, &fonts, &scene, &[(operand, 1)]);
                    window.finish(&fonts).unwrap();
                    assert_eq!(
                        window
                            .step(&mut scene, &mut fonts, 11, false, false)
                            .unwrap(),
                        0
                    );
                    assert_eq!(window.pen, (0, 0));
                    let bitmap = scene
                        .get_mut("letters", 0, false)
                        .unwrap()
                        .unwrap()
                        .bitmap
                        .as_mut()
                        .unwrap();
                    assert_eq!(bitmap.size(), (7, 5));
                    assert_eq!(bitmap.has_alpha(), version == 247 || alpha);
                    assert!(
                        bitmap
                            .pixels_mut()
                            .unwrap()
                            .pixels()
                            .all(|p| p.0 == [0, 0, 0, 0]),
                        "version={version}, alpha={alpha}, operand={operand:?}"
                    );
                }
            }
        }
    }
}
