use std::collections::{BTreeMap, BTreeSet};
use std::io;

use yuris_core::vm::{CgActPlan, VisualCommand, VisualResult, cgact_operations};
use yuris_host::{Bitmap, FontEntry, Fonts, TextStyle, TextVersion};

use super::render::graphics::decode_text;

const MONO_FONT: &[&[u8]] = &[
    b"NO",
    b"NAME",
    b"ANTIALIASING",
    b"COLOR",
    b"DRAWMODE",
    b"SIZE",
];
const EROGE_FONT: &[&[u8]] = &[
    b"NO",
    b"NAME",
    b"ANTIALIASING",
    b"COLOR",
    b"COLOR2",
    b"DRAWMODE",
    b"SX",
    b"SY",
    b"BOLD",
];
const BANK_FONT: &[&[u8]] = &[
    b"NO",
    b"NAME",
    b"ANTIALIASING",
    b"COLOR",
    b"COLOR2",
    b"DRAWMODE",
    b"SX",
    b"SY",
    b"BOLD",
    b"BNO",
];
const ROTATABLE_FONT: &[&[u8]] = &[
    b"NO",
    b"NAME",
    b"ANTIALIASING",
    b"COLOR",
    b"COLOR2",
    b"DRAWMODE",
    b"SX",
    b"SY",
    b"BOLD",
    b"BNO",
    b"GRADATION",
    b"ROTATION",
];

pub(super) struct FontState {
    fonts: Fonts,
    banks: [Bank; 8],
    current_bank: usize,
    version: u32,
    base_color2: i32,
    substitutes: BTreeMap<String, String>,
    pub resolved_faces: BTreeSet<(String, String, &'static str)>,
}

/// The WORD stream keeps these fields beside each character.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct BuiltinGlyphStyle {
    pub size: (i16, i16),
    pub color: i32,
    pub color2: i32,
    pub grade: i8,
    pub rotation: i8,
    pub bold: i8,
    pub draw_mode: i8,
}

#[derive(Clone)]
struct Bank {
    index: Option<usize>,
    request: Option<Vec<u8>>,
    size: (i32, i32),
    color: i32,
    color2: i32,
    grade: i8,
    rotation: i8,
    draw_mode: i8,
    aa: i8,
    bold: i32,
    resolved: Option<(String, i8)>,
}

impl Bank {
    fn new(version: u32) -> Self {
        Self {
            index: None,
            request: None,
            size: (20, 20),
            color: 0xffffff,
            color2: if matches!(version, 247 | 290) {
                -1
            } else {
                0xffffff
            },
            grade: 1,
            rotation: 0,
            draw_mode: 0,
            aa: 1,
            bold: 0,
            resolved: None,
        }
    }

    fn antialiased(&self) -> bool {
        self.aa == 1
    }

    fn style(&self, face: String) -> TextStyle {
        TextStyle {
            face,
            width: i64::from(self.size.0),
            height: i64::from(self.size.1),
            color: rgb(self.color),
            color2: (self.color2 != -1).then(|| rgb(self.color2)),
            gradient: self.grade as u8,
            rotation: self.rotation as u8,
            bold: self.bold as u8 != 0,
            antialias: self.antialiased(),
            compose: self.draw_mode != 0,
        }
    }
}

impl FontState {
    pub(super) fn new(substitutes: BTreeMap<String, String>) -> Self {
        Self {
            fonts: Fonts::windows(),
            banks: std::array::from_fn(|_| Bank::new(0)),
            current_bank: 0,
            version: 0,
            base_color2: -1,
            substitutes,
            resolved_faces: BTreeSet::new(),
        }
    }

    /// Reads the installed fonts while the game starts.
    #[cfg(windows)]
    pub(super) fn read_ahead(&mut self) {
        self.fonts.read_ahead();
    }

    /// An original engine on this machine sees the system's own font names.
    pub(super) fn use_system_names(&mut self) {
        self.fonts.use_system_names();
    }

    pub(super) fn script_version(&mut self, version: u32) {
        self.version = version;
        self.base_color2 = -1;
        self.banks = std::array::from_fn(|_| Bank::new(version));
        self.current_bank = 0;
    }

    pub(super) fn builtin_style(&self) -> BuiltinGlyphStyle {
        let bank = &self.banks[0];
        BuiltinGlyphStyle {
            size: (bank.size.0 as i16, bank.size.1 as i16),
            color: bank.color,
            color2: self.base_color2,
            grade: bank.grade,
            rotation: bank.rotation,
            bold: bank.bold as i8,
            draw_mode: bank.draw_mode,
        }
    }

    /// Native text uses the selected face and current AA/draw mode, but
    /// restores the character's saved size and colours before drawing it.
    pub(super) fn builtin_glyph(
        &mut self,
        bitmap: &mut Bitmap,
        text: &[u8],
        position: (i64, i64),
        saved: BuiltinGlyphStyle,
    ) -> io::Result<i64> {
        let previous = self.banks[0].clone();
        let bank = &mut self.banks[0];
        bank.size = (i32::from(saved.size.0), i32::from(saved.size.1));
        bank.color = saved.color;
        bank.color2 = saved.color2;
        bank.grade = saved.grade;
        bank.rotation = saved.rotation;
        if matches!(self.version, 481 | 555) {
            bank.bold = i32::from(saved.bold);
        }
        if matches!(self.version, 290 | 500) {
            bank.draw_mode = saved.draw_mode;
        }
        bank.resolved = None;
        let result = self.paint_builtin(bitmap, text, position);
        self.banks[0] = previous;
        result
    }

    fn paint_builtin(
        &mut self,
        bitmap: &mut Bitmap,
        text: &[u8],
        position: (i64, i64),
    ) -> io::Result<i64> {
        let version = self.raster_version(false);
        let (face, pitch) = self.face(version, 0)?;
        let style = self.banks[0].style(face);
        #[cfg(windows)]
        {
            let paint = || yuris_host::GlyphPaint {
                style: &style,
                version,
                set: 0,
                pitch,
            };
            let (width, _) = self.fonts.measure_first(text, paint())?;
            let canvas = bitmap.size();
            let within = position.0 >= 0
                && position.1 >= 0
                && position.0 <= canvas.0 - style.width
                && position.1 <= canvas.1 - style.height;
            self.fonts.draw_glyphs(bitmap, text, position, paint())?;
            Ok(if self.version == 247 && !within {
                0
            } else {
                width
            })
        }
        #[cfg(not(windows))]
        {
            let _ = (bitmap, text, position, pitch, style);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "native text-window glyph metrics require Windows GDI",
            ))
        }
    }

    fn properties(&self) -> &'static [&'static [u8]] {
        match self.version {
            247 => MONO_FONT,
            290 => EROGE_FONT,
            500 => BANK_FONT,
            _ => ROTATABLE_FONT,
        }
    }

    fn bank(&self, cmd: &VisualCommand<'_>) -> io::Result<usize> {
        let bank = if matches!(self.version, 247 | 290) {
            0
        } else {
            number(cmd, b"BNO").unwrap_or(self.current_bank as i64)
        };
        self.checked_bank(bank)
    }

    fn checked_bank(&self, bank: i64) -> io::Result<usize> {
        usize::try_from(bank)
            .ok()
            .filter(|&bank| bank < self.banks.len())
            .ok_or_else(|| invalid("font BNO must be in 0..=7"))
    }

    pub(super) fn start_cgact(&mut self, cmd: &VisualCommand<'_>) -> io::Result<CgActPlan> {
        let plan = cgact_operations(self.version, |field| cmd.operand(field).is_some());
        if plan.prefix().any(|op| op == b"BNO") {
            let bank =
                number(cmd, b"BNO").ok_or_else(|| invalid("font BNO requires an integer"))?;
            self.current_bank = self.checked_bank(bank)?;
        }
        Ok(plan)
    }

    pub(super) fn finish_cgact(&mut self, plan: CgActPlan) {
        if plan.reset_bank {
            self.current_bank = 0;
        }
    }

    pub(super) fn cgact_without_drawing(&mut self, cmd: &VisualCommand<'_>) -> io::Result<()> {
        let plan = self.start_cgact(cmd)?;
        // Without a string the original stops here and keeps the bank.
        if !plan.prefix().any(|op| op == b"TEXT") || text_operand(cmd)?.is_some() {
            self.finish_cgact(plan);
        }
        Ok(())
    }

    pub(super) fn command(&mut self, cmd: &VisualCommand<'_>) -> io::Result<Vec<&'static [u8]>> {
        let mut used = self.properties().to_vec();
        let bank = self.bank(cmd)?;
        self.current_bank = bank;
        let old = &self.banks[0];
        let mut next = self.banks[bank].clone();
        // Only Windows enumerates fonts. Without records NO selects nothing.
        let records = self.fonts.catalog()?.len();
        if let Some(index) = number(cmd, b"NO")
            && records != 0
        {
            let index = valid_index(index, records)? + 1;
            // The setter receives NO verbatim after the one-based range check.
            if index < records {
                next.index = Some(index);
                next.request = None;
            }
        }
        if let Some(name) = cmd.operand(b"NAME").and_then(|name| name.text()) {
            let name = name.split(|&byte| byte == 0).next().unwrap_or_default();
            if !name.is_empty() {
                if let Some(index) = self
                    .fonts
                    .catalog()?
                    .iter()
                    .position(|entry| entry.name == name)
                {
                    next.index = Some(index);
                    next.request = None;
                } else {
                    // Keep FONTINFO's catalog selection. The rendering face
                    // still follows the configured Windows substitute.
                    next.request = Some(name.to_vec());
                }
            }
        }
        for &property in self.properties() {
            let Some(operand) = cmd.operand(property) else {
                continue;
            };
            if matches!(property, b"NO" | b"NAME" | b"BNO") {
                continue;
            }
            let Some(value) = operand.integer() else {
                used.retain(|&name| name != property);
                continue;
            };
            let set = |previous, max| assign(previous, value, operand.assignment, max);
            match property {
                b"SIZE" => {
                    let size = set(old.size.0, 256);
                    next.size = (size, size);
                }
                b"SX" => next.size.0 = set(old.size.0, 256),
                b"SY" => next.size.1 = set(old.size.1, 256),
                b"COLOR" => next.color = set(old.color, 0xffffff),
                b"COLOR2" => next.color2 = set(self.base_color2, 0xffffff),
                b"GRADATION" => next.grade = set(i32::from(old.grade), 8) as i8,
                b"ROTATION" => next.rotation = set(i32::from(old.rotation), 8) as i8,
                b"ANTIALIASING" => next.aa = value as i8,
                b"DRAWMODE" => next.draw_mode = set(i32::from(old.draw_mode), 1) as i8,
                b"BOLD" => next.bold = set(old.bold, 1),
                _ => unreachable!(),
            }
        }
        let previous = &self.banks[bank];
        if (next.index, &next.request, next.size.0, next.aa, next.bold)
            != (
                previous.index,
                &previous.request,
                previous.size.0,
                previous.aa,
                previous.bold,
            )
        {
            next.resolved = None;
        }
        if bank == 0 && self.version != 247 && cmd.operand(b"COLOR2").is_some() {
            self.base_color2 = next.color2;
        }
        self.banks[bank] = next;
        self.current_bank = 0;
        Ok(used)
    }

    fn face(&mut self, version: TextVersion, bank: usize) -> io::Result<(String, i8)> {
        let bank = &mut self.banks[bank];
        if let Some(resolved) = &bank.resolved {
            return Ok(resolved.clone());
        }
        let catalog = self.fonts.catalog()?;
        // The default names are CP932 bytes, so on a system with another code
        // page the native search ends at the first record. Draw those banks
        // with the font the games expect.
        let unmatched =
            bank.request.is_none() && bank.index.is_none() && default_record(catalog).is_none();
        let entry = if unmatched {
            self.fonts.record_of("ＭＳ ゴシック")?.cloned()
        } else {
            selected_entry(catalog, bank).cloned()
        };
        let requested = match (&bank.request, &entry) {
            (Some(raw), _) => decode_text(raw)?.into_owned(),
            (None, Some(entry)) => entry.display_name()?,
            _ => "MS Gothic".to_owned(),
        };
        let selected = entry.as_ref().filter(|_| bank.request.is_none());
        let (face, record_pitch, source) =
            if let Some(override_face) = self.substitutes.get(&requested) {
                self.fonts.require(override_face)?;
                (override_face.clone(), None, "override")
            } else if let Some(entry) = selected {
                (requested.clone(), Some(entry.pitch), "installed")
            } else {
                let (face, mapped) = self.fonts.resolve(
                    &requested,
                    version.raster_height(i64::from(bank.size.0), bank.antialiased()),
                    bank.bold as u8 != 0,
                    version.charset(),
                )?;
                (face, None, if mapped { "GDI" } else { "installed" })
            };
        // The width mode is the pitch of the record that the native name
        // search selects. A Japanese system lists an installed face under its
        // Japanese name, so a face drawn by name takes the pitch of its own
        // record. A face that is not installed matches no native record and
        // keeps the prior selection. The host instead takes the record of the
        // face that GDI maps it to, and the selected record's pitch only when
        // that face has none.
        let pitch = match record_pitch {
            Some(pitch) => pitch,
            None => {
                let kept = entry.as_ref().map_or(0, |entry| entry.pitch);
                self.fonts
                    .record_of(&face)?
                    .map_or(kept, |entry| entry.pitch)
            }
        };
        self.resolved_faces
            .insert((requested, face.clone(), source));
        bank.resolved = Some((face.clone(), pitch));
        Ok((face, pitch))
    }

    pub(super) fn draw(
        &mut self,
        bitmap: &mut Bitmap,
        cmd: &VisualCommand<'_>,
        cross: bool,
    ) -> io::Result<()> {
        let text = text_operand(cmd)?.unwrap_or_default();
        if text.first().is_none_or(|&byte| byte == 0) {
            return Ok(());
        }
        let version = self.raster_version(cross);
        let bank = self.bank(cmd)?;
        let (face, pitch) = self.face(version, bank)?;
        let style = self.banks[bank].style(face);
        let position = (
            number(cmd, b"X").unwrap_or(0),
            number(cmd, b"Y").unwrap_or(0),
        );
        let set = number(cmd, b"SET").unwrap_or(0) as i32;
        #[cfg(windows)]
        return self.fonts.draw_glyphs(
            bitmap,
            text,
            position,
            yuris_host::GlyphPaint {
                style: &style,
                version,
                set,
                pitch,
            },
        );
        #[cfg(not(windows))]
        {
            let _ = (set, pitch);
            self.fonts
                .draw(bitmap.pixels_mut()?, &decode_text(text)?, position, &style)
        }
    }

    pub(super) fn query(&mut self, cmd: &VisualCommand<'_>) -> io::Result<VisualResult> {
        let has = |name: &[u8]| cmd.operand(name).is_some();
        let flag = |name: &[u8]| number(cmd, name) == Some(1);
        let base = &self.banks[0];
        let is_247 = self.version == 247;
        let rotatable = matches!(self.version, 481 | 555);
        let scalar = [
            (has(b"ANTIALIASING"), i32::from(base.aa)),
            (has(b"COLOR"), base.color),
            (!is_247 && has(b"COLOR2"), self.base_color2),
            (rotatable && has(b"GRADATION"), i32::from(base.grade)),
            (rotatable && has(b"ROTATION"), i32::from(base.rotation)),
            (has(b"DRAWMODE"), i32::from(base.draw_mode)),
            (is_247 && has(b"SIZE"), base.size.0),
            (!is_247 && has(b"SX"), base.size.0),
            (!is_247 && has(b"SY"), base.size.1),
            (
                !matches!(self.version, 247 | 290) && has(b"BOLD"),
                i32::from(base.bold as i8),
            ),
        ];
        if let Some((_, value)) = scalar.into_iter().find(|&(present, _)| present) {
            return Ok(VisualResult::Integer(i64::from(value)));
        }
        if flag(b"NUM") {
            return Ok(VisualResult::Integer(self.fonts.catalog()?.len() as i64));
        }
        if has(b"PITCH") {
            return Ok(VisualResult::Integer(0));
        }
        let measure_x = has(b"X");
        if measure_x || has(b"Y") || is_247 && (has(b"SX") || has(b"SY")) {
            let horizontal = measure_x || !has(b"Y") && has(b"SX");
            let measured = self.measure(cmd)?;
            return Ok(VisualResult::Integer(if horizontal {
                measured.0
            } else {
                measured.1
            }));
        }
        if flag(b"NAME") || flag(b"LANG") {
            let catalog = self.fonts.catalog()?;
            if catalog.is_empty() {
                return Ok(if flag(b"NAME") {
                    VisualResult::Text(Vec::new())
                } else {
                    VisualResult::Integer(1)
                });
            }
            let entry = match number(cmd, b"NO") {
                Some(index) => &catalog[valid_index(index, catalog.len())?],
                None => selected_entry(catalog, &self.banks[self.current_bank])
                    .ok_or_else(|| invalid("font NO is outside the enumerated catalog"))?,
            };
            return Ok(if flag(b"NAME") {
                VisualResult::Text(entry.name.clone())
            } else {
                VisualResult::Integer(entry.language)
            });
        }
        Ok(if matches!(self.version, 247 | 290) {
            VisualResult::Unchanged
        } else {
            VisualResult::Integer(0)
        })
    }

    fn measure(&mut self, cmd: &VisualCommand<'_>) -> io::Result<(i64, i64)> {
        let Some(text) = cmd.operand(b"SETSTR").and_then(|value| value.text()) else {
            return Ok((0, 0));
        };
        // Measuring needs GDI, which also supplies the font records.
        if self.fonts.catalog()?.is_empty() {
            return Ok((0, 0));
        }
        #[cfg(windows)]
        {
            let version = self.raster_version(false);
            let (face, pitch) = self.face(version, 0)?;
            let style = self.banks[0].style(face);
            self.fonts.measure_first(
                text,
                yuris_host::GlyphPaint {
                    style: &style,
                    version,
                    set: 0,
                    pitch,
                },
            )
        }
        #[cfg(not(windows))]
        {
            let _ = text;
            Ok((0, 0))
        }
    }

    fn raster_version(&self, cross: bool) -> TextVersion {
        match self.version {
            247 => TextVersion::V247,
            290 => TextVersion::V290,
            500 => TextVersion::V500,
            555 if cross => TextVersion::V555Cross,
            555 => TextVersion::V555Nine,
            _ => TextVersion::V481,
        }
    }
}

fn number(cmd: &VisualCommand<'_>, name: &[u8]) -> Option<i64> {
    cmd.operand(name).and_then(|operand| operand.integer())
}

fn rgb(color: i32) -> [u8; 3] {
    [(color >> 16) as u8, (color >> 8) as u8, color as u8]
}

fn valid_index(index: i64, length: usize) -> io::Result<usize> {
    let index = i64::from(index as i32);
    usize::try_from(index - 1)
        .ok()
        .filter(|&index| index < length)
        .ok_or_else(|| invalid("font NO is outside the enumerated catalog"))
}

fn selected_entry<'a>(catalog: &'a [FontEntry], bank: &Bank) -> Option<&'a FontEntry> {
    let index = bank
        .index
        .unwrap_or_else(|| default_record(catalog).unwrap_or(0));
    catalog.get(index)
}

fn default_record(catalog: &[FontEntry]) -> Option<usize> {
    let find = |face: &[u8]| catalog.iter().position(|entry| entry.name == face);
    find(b"\x82\x6c\x82\x72 \x83\x53\x83\x56\x83\x62\x83\x4e").or_else(|| {
        [
            &b"\x95\x57\x8f\x80\x83\x53\x83\x56\x83\x62\x83\x4e"[..], // 標準ゴシック
            b"\x82\x6c\x82\x72 \x82\x6f\x83\x53\x83\x56\x83\x62\x83\x4e", // ＭＳ Ｐゴシック
            b"\x82\x6c\x82\x72 \x96\xbe\x92\xa9",                     // ＭＳ 明朝
            b"\x95\x57\x8f\x80\x96\xbe\x92\xa9",                      // 標準明朝
        ]
        .into_iter()
        .rev()
        .find_map(find)
    })
}

fn assign(previous: i32, value: i64, assignment: u8, maximum: i64) -> i32 {
    let base = i64::from(previous);
    let value = match assignment {
        0 => value,
        // An addition is not limited from below, nor a subtraction from above.
        1 => base.wrapping_add(value).min(maximum),
        2 => base.wrapping_sub(value).max(0),
        3 => base.wrapping_mul(value).clamp(0, maximum),
        4 if value != 0 => base.wrapping_div(value).clamp(0, maximum),
        _ => base,
    };
    value as i32
}

fn text_operand<'a>(cmd: &'a VisualCommand<'_>) -> io::Result<Option<&'a [u8]>> {
    cmd.operand(b"SETSTR")
        .map(|value| {
            value
                .text()
                .ok_or_else(|| invalid("CGACT SETSTR needs a string"))
        })
        .transpose()
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yuris_core::vm::VisualOperand;

    fn command<'a>(name: &'a [u8], fields: &[(&'a [u8], i64)]) -> VisualCommand<'a> {
        VisualCommand {
            name,
            operands: fields
                .iter()
                .map(|&(name, value)| VisualOperand::new(name, VisualResult::Integer(value)))
                .collect(),
        }
    }

    fn integer(value: VisualResult) -> i64 {
        match value {
            VisualResult::Integer(value) => value,
            _ => panic!("expected an integer"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn fontinfo_catalog_uses_the_original_order_one_based_no_and_exact_flags() {
        let mut fonts = FontState::new(BTreeMap::new());
        let records = fonts.fonts.catalog().unwrap().to_vec();
        assert!(records.len() > 1);
        for version in [247, 290, 481, 500, 555] {
            fonts.script_version(version);
            let mut check = |fields: &[(&[u8], i64)]| fonts.query(&command(b"FONTINFO", fields));
            assert_eq!(
                integer(check(&[(b"NUM", 1), (b"NAME", 1), (b"NO", 0)]).unwrap()),
                records.len() as i64
            );
            assert!(
                matches!(check(&[(b"NAME", 1), (b"NO", 1)]).unwrap(), VisualResult::Text(bytes) if bytes == records[0].name)
            );
            assert_eq!(
                integer(check(&[(b"LANG", 1), (b"NO", 2)]).unwrap()),
                records[1].language
            );
            assert!(check(&[(b"NAME", 1), (b"NO", 0)]).is_err());
            assert!(check(&[(b"LANG", 1), (b"NO", records.len() as i64 + 1)]).is_err());
            let no_query = check(&[(b"NAME", 2), (b"NUM", 3)]).unwrap();
            if matches!(version, 247 | 290) {
                assert!(matches!(no_query, VisualResult::Unchanged));
            } else {
                assert_eq!(integer(no_query), 0);
            }
            fonts.command(&command(b"FONT", &[(b"NO", 1)])).unwrap();
            fonts
                .command(&command(b"FONT", &[(b"NO", records.len() as i64)]))
                .unwrap();
            assert!(
                matches!(fonts.query(&command(b"FONTINFO", &[(b"NAME", 1)])).unwrap(), VisualResult::Text(bytes) if bytes == records[1].name)
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn fontinfo_names_the_font_of_the_bank_that_cgact_left() {
        for version in [481, 500, 555] {
            let mut fonts = FontState::new(BTreeMap::new());
            fonts.script_version(version);
            let name = |fonts: &mut FontState| {
                let query = command(b"FONTINFO", &[(b"NAME", 1)]);
                let VisualResult::Text(name) = fonts.query(&query).unwrap() else {
                    panic!("expected a name");
                };
                name
            };
            for (bank, number) in [(0, 1), (1, 2)] {
                let fields = [(b"BNO".as_slice(), bank), (b"NO", number)];
                fonts.command(&command(b"FONT", &fields)).unwrap();
            }
            let first = name(&mut fonts);
            let act = command(b"CGACT", &[(b"BNO", 1), (b"COPY", 1)]);
            fonts.cgact_without_drawing(&act).unwrap();
            assert_ne!(name(&mut fonts), first, "{version}");
            let act = command(b"CGACT", &[(b"BNO", 1)]);
            fonts.cgact_without_drawing(&act).unwrap();
            assert_eq!(name(&mut fonts), first, "{version}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn fontinfo_measures_an_empty_string_as_one_byte() {
        let mut fonts = FontState::new(BTreeMap::new());
        for version in [247, 290, 481, 500, 555] {
            fonts.script_version(version);
            fonts.banks[0].size = (30, 26);
            let mut size = |text: Option<&[u8]>, pitch| {
                fonts.banks[0].resolved = Some(("MS Gothic".to_owned(), pitch));
                let mut command = command(b"FONTINFO", &[]);
                if let Some(text) = text {
                    let text = VisualResult::Text(text.to_vec());
                    command.operands.push(VisualOperand::new(b"SETSTR", text));
                }
                fonts.measure(&command).unwrap()
            };
            let height = if matches!(version, 290 | 500) { 30 } else { 26 };
            assert_eq!(size(Some(b""), 0), (15, height), "{version}");
            assert_eq!(size(Some(b""), 0), size(Some(b"A"), 0));
            assert_eq!(size(Some(b""), 1), (4, 4));
            assert_eq!(size(None, 0), (0, 0));
        }
    }

    #[cfg(windows)]
    #[test]
    fn builtin_glyph_restores_saved_character_size_without_changing_the_font_bank() {
        for version in [247, 290, 481, 500] {
            let mut fonts = FontState::new(BTreeMap::new());
            fonts.script_version(version);
            fonts.banks[0].request = Some(b"MS Gothic".to_vec());
            fonts.banks[0].aa = 0;
            fonts.banks[0].size = (31, 29);
            fonts.banks[0].color = 0x13579b;
            let current = fonts.builtin_style();
            let saved = BuiltinGlyphStyle {
                size: (17, 23),
                color: 0xe18b35,
                color2: -1,
                grade: 1,
                rotation: 0,
                bold: 0,
                draw_mode: 0,
            };
            let mut bitmap = Bitmap::solid(61, 47, [0, 0, 0, 255]).unwrap();
            // Fixed-pitch ASCII advances by trunc(17/2), even though the
            // current FONT width is 31. The glyph must also be visible.
            assert_eq!(
                fonts
                    .builtin_glyph(&mut bitmap, b"M", (7, 5), saved)
                    .unwrap(),
                8,
                "{version}"
            );
            let mut clipped = Bitmap::solid(13, 47, [0, 0, 0, 255]).unwrap();
            assert_eq!(
                fonts
                    .builtin_glyph(&mut clipped, b"M", (7, 5), saved)
                    .unwrap(),
                if version == 247 { 0 } else { 8 },
                "{version}"
            );
            assert_eq!(fonts.builtin_style(), current);
            assert!(
                bitmap
                    .pixels_mut()
                    .unwrap()
                    .pixels()
                    .any(|pixel| pixel.0[..3] == [0xe1, 0x8b, 0x35]),
                "{version}"
            );
        }
    }

    #[test]
    fn text_mode_continues_without_a_system_font_catalog() {
        for version in [247, 290, 481, 500, 555] {
            let mut fonts = FontState::new(BTreeMap::new());
            fonts.fonts = Fonts::windows().with_catalog(Vec::new());
            fonts.script_version(version);
            let size = if version == 247 { b"SIZE" } else { &b"SX"[..] };
            fonts
                .command(&command(b"FONT", &[(b"NO", 3), (size, 31)]))
                .unwrap();
            assert_eq!(fonts.banks[0].size.0, 31);
            let mut query = |fields: &[(&[u8], i64)]| {
                let mut command = command(b"FONTINFO", fields);
                let text = VisualResult::Text(b"A".to_vec());
                command.operands.push(VisualOperand::new(b"SETSTR", text));
                fonts.query(&command).unwrap()
            };
            assert_eq!(integer(query(&[(b"NUM", 1)])), 0);
            for no in [&[][..], &[(b"NO".as_slice(), 1)]] {
                let mut query = |name: &'static [u8]| query(&[&[(name, 1)], no].concat());
                assert_eq!(integer(query(b"X")), 0);
                assert_eq!(integer(query(b"Y")), 0);
                assert_eq!(integer(query(b"LANG")), 1);
                let name = query(b"NAME");
                assert!(matches!(name, VisualResult::Text(name) if name.is_empty()));
            }
        }
    }

    #[test]
    fn font_compound_assignments_start_from_the_base_bank_and_keep_native_limits() {
        for (assignment, value, size) in [
            (1, 15, 35),
            (1, 300, 256),
            (1, -30, -10),
            (2, 5, 15),
            (2, 30, 0),
            (2, -300, 320),
            (3, 3, 60),
            (3, 20, 256),
            (3, -1, 0),
            (4, 3, 6),
            (4, -1, 0),
            (4, 0, 20),
            (5, 7, 20),
            (0, 300, 300),
        ] {
            let mut fonts = FontState::new(BTreeMap::new());
            fonts.script_version(481);
            // Bank 3 has a size of its own; the operators read bank 0.
            fonts.banks[3].size.0 = 99;
            let mut change = command(b"FONT", &[(b"BNO", 3), (b"SX", value)]);
            change.operands[1].assignment = assignment;
            fonts.command(&change).unwrap();
            assert_eq!(fonts.banks[3].size.0, size, "operator {assignment} {value}");
            assert_eq!(fonts.banks[0].size.0, 20);
        }

        let mut fonts = FontState::new(BTreeMap::new());
        fonts.script_version(481);
        fonts.command(&command(b"FONT", &[(b"COLOR2", 0)])).unwrap();
        let mut change = command(b"FONT", &[(b"COLOR2", -1)]);
        change.operands[0].assignment = 1;
        fonts.command(&change).unwrap();
        assert_eq!(fonts.banks[0].color2, -1);
    }

    #[test]
    fn font_skips_and_reports_text_in_a_numeric_property() {
        let mut fonts = FontState::new(BTreeMap::new());
        fonts.script_version(481);
        let mut change = command(b"FONT", &[(b"SY", 31)]);
        let text = VisualResult::Text(b"12".to_vec());
        change.operands.push(VisualOperand::new(b"SX", text));
        let used = fonts.command(&change).unwrap();
        assert!(used.contains(&b"SY".as_slice()) && !used.contains(&b"SX".as_slice()));
        assert_eq!(fonts.banks[0].size, (20, 31));
    }

    fn record(name: &[u8], pitch: i8) -> FontEntry {
        FontEntry {
            name: name.to_vec(),
            language: 1,
            pitch,
            japanese: false,
        }
    }

    /// The installed fonts with these records, or `None` without MS Gothic.
    #[cfg(windows)]
    fn with_ms_gothic(catalog: Vec<FontEntry>) -> Option<Fonts> {
        let mut fonts = Fonts::windows().with_catalog(catalog);
        match fonts.require("MS Gothic") {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                eprintln!("skipped: MS Gothic is not installed");
                None
            }
            result => {
                result.unwrap();
                Some(fonts)
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn default_font_is_ms_gothic_when_the_records_use_another_code_page() {
        let system = vec![record(b"System", 1), record(b"MS Gothic", 0)];
        let mut fonts = FontState::new(BTreeMap::new());
        let Some(installed) = with_ms_gothic(system) else {
            return;
        };
        fonts.fonts = installed;
        for version in [247, 290, 481, 500, 555] {
            fonts.script_version(version);
            let raster = fonts.raster_version(false);
            // FONTINFO still names the record the native search selects.
            let name = fonts.query(&command(b"FONTINFO", &[(b"NAME", 1)])).unwrap();
            assert!(matches!(name, VisualResult::Text(name) if name == b"System"));
            assert_eq!(
                fonts.face(raster, 0).unwrap(),
                ("MS Gothic".to_owned(), 0),
                "{version}"
            );
            // A record the script selects itself is kept.
            fonts.banks[0].index = Some(0);
            fonts.banks[0].resolved = None;
            assert_eq!(
                fonts.face(raster, 0).unwrap(),
                ("System".to_owned(), 1),
                "{version}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_japanese_face_name_takes_the_pitch_of_its_installed_record() {
        // CP932 for ＭＳ ゴシック, which this catalog lists as MS Gothic.
        let gothic = b"\x82\x6c\x82\x72 \x83\x53\x83\x56\x83\x62\x83\x4e";
        let font = |fields: &[(&'static [u8], i64)]| {
            let mut font = command(b"FONT", fields);
            let name = VisualResult::Text(gothic.to_vec());
            font.operands.push(VisualOperand::new(b"NAME", name));
            font
        };
        let mut fonts = FontState::new(BTreeMap::new());
        let catalog = vec![record(b"System", 1), record(b"MS Gothic", 0)];
        let Some(installed) = with_ms_gothic(catalog) else {
            return;
        };
        fonts.fonts = installed;
        for version in [247, 290, 481, 500, 555] {
            fonts.script_version(version);
            fonts.command(&font(&[])).unwrap();
            let raster = fonts.raster_version(false);
            assert_eq!(
                fonts.face(raster, 0).unwrap(),
                ("ＭＳ ゴシック".to_owned(), 0),
                "{version}"
            );
        }
        // A fixed-pitch record advances a double-byte character by the full
        // width, so the second character starts at X + SX.
        fonts.command(&font(&[(b"SX", 38), (b"SY", 38)])).unwrap();
        let mut draw = |pieces: &[(&[u8], i64)]| {
            let mut bitmap = Bitmap::solid(120, 60, [0, 0, 0, 255]).unwrap();
            for &(text, x) in pieces {
                let mut text_command = command(b"CGACT", &[(b"X", x), (b"Y", 4)]);
                let text = VisualResult::Text(text.to_vec());
                text_command
                    .operands
                    .push(VisualOperand::new(b"SETSTR", text));
                fonts.draw(&mut bitmap, &text_command, false).unwrap();
            }
            bitmap.pixels_mut().unwrap().clone()
        };
        // さん, then さ and ん drawn apart.
        let together = draw(&[(b"\x82\xb3\x82\xf1", 5)]);
        let apart = draw(&[(b"\x82\xb3", 5), (b"\x82\xf1", 5 + 38)]);
        assert!(together == apart, "the second character moved");
    }

    #[test]
    fn default_font_prefers_ms_gothic_then_the_last_native_candidate() {
        // CP932 for ＭＳ ゴシック, ＭＳ Ｐゴシック and ＭＳ 明朝.
        let gothic = [
            0x82, 0x6c, 0x82, 0x72, 0x20, 0x83, 0x53, 0x83, 0x56, 0x83, 0x62, 0x83, 0x4e,
        ];
        let p_gothic = [
            0x82, 0x6c, 0x82, 0x72, 0x20, 0x82, 0x6f, 0x83, 0x53, 0x83, 0x56, 0x83, 0x62, 0x83,
            0x4e,
        ];
        let mincho = [0x82, 0x6c, 0x82, 0x72, 0x20, 0x96, 0xbe, 0x92, 0xa9];
        let bank = Bank::new(481);
        let find = |names: &[&[u8]]| {
            let catalog: Vec<_> = names.iter().map(|name| record(name, 1)).collect();
            selected_entry(&catalog, &bank).map(|entry| entry.name.clone())
        };
        let found = find(&[b"System", &p_gothic, &mincho, &gothic]);
        assert_eq!(found.as_deref(), Some(&gothic[..]));
        for names in [
            [&b"System"[..], &p_gothic, &mincho],
            [b"System", &mincho, &p_gothic],
        ] {
            assert_eq!(find(&names).as_deref(), Some(&mincho[..]));
        }
        assert_eq!(
            find(&[b"System", b"Arial"]).as_deref(),
            Some(&b"System"[..])
        );
        assert_eq!(find(&[]), None);
    }

    #[test]
    fn font_uses_antialiasing_only_for_a_byte_equal_to_one() {
        let mut fonts = FontState::new(BTreeMap::new());
        for version in [247, 290, 481, 500, 555] {
            fonts.script_version(version);
            for (value, active) in [(0, false), (1, true), (2, false), (255, false)] {
                fonts
                    .command(&command(b"FONT", &[(b"ANTIALIASING", value)]))
                    .unwrap();
                let style = fonts.banks[0].style(String::new());
                assert_eq!(style.antialias, active, "{version} AA={value}");
            }
        }
    }

    #[test]
    fn fontinfo_uses_versioned_size_and_base_color2_defaults() {
        let mut fonts = FontState::new(BTreeMap::new());
        fonts.script_version(247);
        fonts.command(&command(b"FONT", &[(b"SIZE", 27)])).unwrap();
        assert_eq!(
            integer(fonts.query(&command(b"FONTINFO", &[(b"SIZE", 0)])).unwrap()),
            27
        );
        assert_eq!(fonts.banks[0].size, (27, 27));
        assert!(matches!(
            fonts
                .query(&command(b"FONTINFO", &[(b"COLOR2", 0)]))
                .unwrap(),
            VisualResult::Unchanged
        ));
        fonts.script_version(481);
        assert_eq!(
            integer(
                fonts
                    .query(&command(b"FONTINFO", &[(b"COLOR2", 0)]))
                    .unwrap()
            ),
            -1
        );
        assert_eq!(fonts.banks[0].color2, 0xffffff);
        fonts.command(&command(b"FONT", &[(b"BOLD", 255)])).unwrap();
        assert_eq!(
            integer(fonts.query(&command(b"FONTINFO", &[(b"BOLD", 0)])).unwrap()),
            -1
        );
        fonts.script_version(290);
        fonts
            .command(&command(b"FONT", &[(b"BOLD", 1), (b"SX", 11), (b"SY", 23)]))
            .unwrap();
        assert!(matches!(
            fonts.query(&command(b"FONTINFO", &[(b"BOLD", 1)])).unwrap(),
            VisualResult::Unchanged
        ));
        assert_eq!(
            integer(fonts.query(&command(b"FONTINFO", &[(b"SY", 0)])).unwrap()),
            23
        );
    }

    #[test]
    fn fontinfo_reads_the_base_slot_with_native_priority_and_signed_color2() {
        let mut fonts = FontState::new(BTreeMap::new());
        fonts.script_version(481);
        fonts
            .command(&command(
                b"FONT",
                &[
                    (b"COLOR", 0x87452a),
                    (b"COLOR2", -1),
                    (b"SX", 19),
                    (b"SY", 13),
                    (b"GRADATION", 5),
                    (b"ROTATION", 3),
                    (b"DRAWMODE", 1),
                ],
            ))
            .unwrap();
        fonts
            .command(&command(
                b"FONT",
                &[(b"BNO", 3), (b"COLOR", 0x356cad), (b"SX", 27)],
            ))
            .unwrap();
        for (field, value) in [
            (b"COLOR".as_slice(), 0x87452a),
            (b"COLOR2", -1),
            (b"SX", 19),
            (b"SY", 13),
            (b"GRADATION", 5),
            (b"ROTATION", 3),
            (b"DRAWMODE", 1),
            (b"ANTIALIASING", 1),
        ] {
            assert_eq!(
                integer(
                    fonts
                        .query(&command(b"FONTINFO", &[(field, 0), (b"NO", -3)]))
                        .unwrap()
                ),
                value
            );
        }
        assert_eq!(
            integer(
                fonts
                    .query(&command(b"FONTINFO", &[(b"SX", 1), (b"COLOR", 0)]))
                    .unwrap()
            ),
            0x87452a,
        );
        assert_eq!(fonts.banks[3].size, (27, 20));
        assert_eq!(fonts.banks[3].color, 0x356cad);
    }
    fn native_saved_style_fixture(version: u32) -> FontState {
        let mut fonts = FontState::new(BTreeMap::new());
        fonts.script_version(version);
        fonts.banks[0].request = Some(b"MS Gothic".to_vec());
        fonts
    }

    #[test]
    fn builtin_style_records_the_native_secondary_colour_and_distinct_dimensions() {
        for version in [247, 290, 481, 500] {
            let mut fonts = native_saved_style_fixture(version);
            assert_eq!(fonts.builtin_style().color2, -1);
            fonts.banks[0].size = if version == 247 { (17, 17) } else { (17, 23) };
            fonts.banks[0].color = 0xe18b35;
            fonts.base_color2 = 0x234fa7;
            fonts.banks[0].grade = 6;
            fonts.banks[0].rotation = 1;
            fonts.banks[0].bold = 1;
            fonts.banks[0].draw_mode = 1;
            assert_eq!(
                fonts.builtin_style(),
                BuiltinGlyphStyle {
                    size: if version == 247 { (17, 17) } else { (17, 23) },
                    color: 0xe18b35,
                    color2: 0x234fa7,
                    grade: 6,
                    rotation: 1,
                    bold: 1,
                    draw_mode: 1,
                }
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn builtin_saved_fields_match_an_independent_native_paint_request() {
        for version in [247, 290, 481, 500] {
            let mut fonts = native_saved_style_fixture(version);
            fonts.banks[0].size = if version == 247 { (31, 31) } else { (31, 29) };
            fonts.banks[0].color = 0x13579b;
            fonts.banks[0].color2 = 0x97531f;
            fonts.base_color2 = 0x97531f;
            fonts.banks[0].grade = if version == 481 { 2 } else { 1 };
            fonts.banks[0].rotation = if version == 481 { 3 } else { 0 };
            fonts.banks[0].bold = i32::from(version != 247);
            fonts.banks[0].draw_mode = 0;
            fonts.banks[0].aa = 1;
            let before = fonts.builtin_style();
            let saved = BuiltinGlyphStyle {
                size: if version == 247 { (17, 17) } else { (17, 23) },
                color: 0xe18b35,
                color2: if version == 247 { -1 } else { 0x234fa7 },
                grade: if version == 481 { 6 } else { 1 },
                rotation: if version == 481 { 1 } else { 0 },
                bold: 0,
                draw_mode: 1,
            };
            // The reference uses explicit native arguments and the already
            // tested host glyph primitive, with no captured pixel golden.
            let style = TextStyle {
                face: "MS Gothic".to_owned(),
                width: 17,
                height: if version == 247 { 17 } else { 23 },
                color: [0xe1, 0x8b, 0x35],
                color2: (version != 247).then_some([0x23, 0x4f, 0xa7]),
                gradient: if version == 481 { 6 } else { 1 },
                rotation: if version == 481 { 1 } else { 0 },
                bold: matches!(version, 290 | 500),
                antialias: true,
                compose: matches!(version, 290 | 500),
            };
            let native_version = match version {
                247 => TextVersion::V247,
                290 => TextVersion::V290,
                481 => TextVersion::V481,
                500 => TextVersion::V500,
                _ => unreachable!(),
            };
            let mut actual = Bitmap::solid(73, 67, [19, 47, 73, 101]).unwrap();
            let mut expected = actual.clone();
            fonts
                .fonts
                .draw_glyphs(
                    &mut expected,
                    b"M",
                    (7, 5),
                    yuris_host::GlyphPaint {
                        style: &style,
                        version: native_version,
                        set: 0,
                        pitch: 0,
                    },
                )
                .unwrap();
            assert_eq!(
                fonts
                    .builtin_glyph(&mut actual, b"M", (7, 5), saved)
                    .unwrap(),
                8
            );
            assert!(
                actual.pixels_mut().unwrap().as_raw() == expected.pixels_mut().unwrap().as_raw(),
                "saved fields {version}"
            );
            assert_eq!(fonts.builtin_style(), before);
        }
    }

    #[test]
    fn an_error_restores_the_current_font_bank() {
        let mut fonts = native_saved_style_fixture(481);
        fonts.banks[0].size = (31, 29);
        let before = fonts.builtin_style();
        let invalid = BuiltinGlyphStyle {
            size: (0, 23),
            color: 0xe18b35,
            color2: -1,
            grade: 6,
            rotation: 1,
            bold: 1,
            draw_mode: 1,
        };
        let mut bitmap = Bitmap::solid(31, 29, [0, 0, 0, 0]).unwrap();
        assert!(
            fonts
                .builtin_glyph(&mut bitmap, b"M", (7, 5), invalid)
                .is_err()
        );
        assert_eq!(fonts.builtin_style(), before);
    }
}
