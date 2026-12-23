use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;
#[cfg(windows)]
use std::thread::JoinHandle;

use fontdue::{Font, FontSettings};
use ttf_parser::name_id;

use crate::composite::paint;
use crate::{Blend, Pixel, Pixels};

const DEFAULT_FACE: &str = "MS Gothic";
const MAX_FACE_BYTES: u64 = 64 * 1024 * 1024;

#[cfg(windows)]
#[allow(unsafe_code)]
mod gdi;
#[cfg_attr(not(windows), allow(dead_code))]
mod glyph;

pub use glyph::{GlyphPaint, TextVersion};

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub enum FontCharset {
    Default,
    ShiftJis,
}

/// The enumerated records, and whether each lists the Japanese character set.
#[cfg(windows)]
type SystemFonts = Vec<(FontEntry, bool)>;

#[cfg(windows)]
type FontThread = JoinHandle<io::Result<(SystemFonts, Option<FaceIndex>)>>;

/// A font file and the index of a face in its collection.
type FaceFile = (PathBuf, u32);

#[derive(Default)]
struct FaceIndex {
    /// Where each installed face name lives.
    files: BTreeMap<String, FaceFile>,
    /// The family name that Japanese Windows lists for each face.
    families: BTreeMap<FaceFile, String>,
}

impl FaceIndex {
    fn get(&self, key: &str) -> Option<&FaceFile> {
        self.files.get(key)
    }

    /// The Japanese family name of the face that `name` selects. Vertical
    /// faces keep their `@`.
    #[cfg(any(windows, test))]
    fn japanese_family(&self, name: &str) -> Option<String> {
        let (at, plain) = match name.strip_prefix('@') {
            Some(plain) => ("@", plain),
            None => ("", name),
        };
        let family = self.families.get(self.get(&face_key(plain))?)?;
        Some(format!("{at}{family}"))
    }
}

#[cfg(windows)]
const GLYPH_BYTES: usize = 12 * 1024 * 1024;

#[cfg(windows)]
#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct GlyphKey {
    width: i64,
    height: i64,
    bold: bool,
    charset: FontCharset,
    bottom_up: bool,
    bytes: [u8; 2],
}

#[cfg(windows)]
#[derive(Default)]
struct GlyphCache {
    glyphs: BTreeMap<String, BTreeMap<GlyphKey, std::sync::Arc<glyph::MonoGlyph>>>,
    bytes: usize,
}

/// An entry returned by Windows, in the same order and encoding as the GDI
/// enumeration callback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontEntry {
    pub name: Vec<u8>,
    pub language: i64,
    pub pitch: i8,
    /// The name is CP932 text whatever the system code page is.
    pub japanese: bool,
}

impl FontEntry {
    pub fn display_name(&self) -> io::Result<String> {
        #[cfg(windows)]
        return gdi::ansi_face(&self.name, self.japanese);
        #[cfg(not(windows))]
        String::from_utf8(self.name.clone()).map_err(io::Error::other)
    }

    #[cfg(any(windows, test))]
    fn ansi(face: &[u8], script: &[u8], pitch: u8) -> Self {
        Self {
            name: before_nul(face).to_vec(),
            language: i64::from(before_nul(script) != b"\x93\xfa\x96\x7b\x8c\xea"),
            pitch: match pitch & 3 {
                1 => 0,
                3 => -1,
                _ => 1,
            },
            japanese: false,
        }
    }

    /// This record as Japanese Windows lists it.
    #[cfg(windows)]
    fn localized(self, shift_jis: bool, index: &FaceIndex) -> io::Result<Self> {
        let name = self.display_name()?;
        let name = index.japanese_family(&name).unwrap_or(name);
        Ok(Self {
            name: gdi::japanese_face(&name)?,
            language: i64::from(!shift_jis),
            japanese: true,
            ..self
        })
    }
}

pub struct Fonts {
    directories: Vec<PathBuf>,
    catalog: Option<Vec<FontEntry>>,
    /// List fonts as this system does, also when it is not Japanese.
    system_names: bool,
    /// Built on the first lookup, so a missing face costs one scan per run.
    index: Option<FaceIndex>,
    /// The same list and index, being read ahead on another thread.
    #[cfg(windows)]
    ahead: Option<FontThread>,
    loaded: BTreeMap<String, Font>,
    #[cfg(windows)]
    glyph_cache: GlyphCache,
    mapped: BTreeMap<(String, i64, bool, FontCharset), String>,
    /// The catalog position of each face looked up by `record_of`.
    records: BTreeMap<String, Option<usize>>,
}

impl Fonts {
    /// The system Fonts folder, then the current user's, which Windows uses
    /// for fonts installed without administrator rights.
    pub fn windows() -> Self {
        Self::in_directories(windows_font_directories(
            std::env::var_os("WINDIR"),
            std::env::var_os("LOCALAPPDATA"),
        ))
    }

    fn in_directories(directories: Vec<PathBuf>) -> Self {
        Self {
            directories,
            catalog: None,
            system_names: false,
            index: None,
            #[cfg(windows)]
            ahead: None,
            loaded: BTreeMap::new(),
            #[cfg(windows)]
            glyph_cache: GlyphCache::default(),
            mapped: BTreeMap::new(),
            records: BTreeMap::new(),
        }
    }

    /// Uses these records instead of the ones the system enumerates.
    pub fn with_catalog(mut self, entries: Vec<FontEntry>) -> Self {
        self.catalog = Some(entries);
        self.records.clear();
        self
    }

    /// Keeps the names and languages that this system reports to an original
    /// engine.
    pub fn use_system_names(&mut self) {
        self.system_names = true;
        self.catalog = None;
        self.records.clear();
    }

    /// Starts reading the installed fonts on another thread. A game asks for
    /// them while it starts, and hundreds of files take a while.
    #[cfg(windows)]
    pub fn read_ahead(&mut self) {
        let directories = self.directories.clone();
        let index = !self.system_names && !gdi::japanese_system();
        // Without the thread the first lookup reads them.
        self.ahead = std::thread::Builder::new()
            .name("fonts".into())
            .spawn(move || {
                let index = index.then(|| index_faces(&directories)).transpose()?;
                Ok((gdi::font_catalog()?, index))
            })
            .ok();
    }

    /// The enumerated fonts. The games look for Japanese names, so another
    /// Windows gets the names that Japanese Windows would list.
    pub fn catalog(&mut self) -> io::Result<&[FontEntry]> {
        if self.catalog.is_none() {
            self.catalog = Some(self.enumerate()?);
        }
        Ok(self.catalog.as_deref().unwrap_or_default())
    }

    #[cfg(windows)]
    fn enumerate(&mut self) -> io::Result<Vec<FontEntry>> {
        let ahead = self.ahead.take().and_then(|thread| thread.join().ok());
        let entries = match ahead {
            Some(Ok((entries, index))) => {
                self.index = self.index.take().or(index);
                entries
            }
            // A second try reports what went wrong.
            Some(Err(_)) | None => gdi::font_catalog()?,
        };
        if self.system_names || gdi::japanese_system() {
            return Ok(entries.into_iter().map(|(entry, _)| entry).collect());
        }
        let index = self.index()?;
        entries
            .into_iter()
            .map(|(entry, shift_jis)| entry.localized(shift_jis, index))
            .collect()
    }

    #[cfg(not(windows))]
    fn enumerate(&mut self) -> io::Result<Vec<FontEntry>> {
        Ok(Vec::new())
    }

    fn index(&mut self) -> io::Result<&FaceIndex> {
        if self.index.is_none() {
            self.index = Some(index_faces(&self.directories)?);
        }
        self.index
            .as_ref()
            .ok_or_else(|| io::Error::other("font index was not built"))
    }

    pub fn require(&mut self, name: &str) -> io::Result<()> {
        self.font(name).map(|_| ())
    }

    /// The first enumerated record of the installed face that `face` names.
    ///
    /// Windows enumerates a face under its name for the system language, so
    /// a Japanese face name may be listed as `MS Gothic`. A record matches
    /// when its name selects the same font file and collection index.
    pub fn record_of(&mut self, face: &str) -> io::Result<Option<&FontEntry>> {
        let key = face_key(face);
        if !self.records.contains_key(&key) {
            self.catalog()?;
            self.index()?;
            let index = self.index.as_ref();
            let target = index.and_then(|index| index.get(&key));
            let found = target.and_then(|target| {
                self.catalog.as_deref()?.iter().position(|entry| {
                    entry.display_name().is_ok_and(|name| {
                        index.and_then(|index| index.get(&face_key(&name))) == Some(target)
                    })
                })
            });
            if self.records.len() == 64 {
                self.records.clear();
            }
            self.records.insert(key.clone(), found);
        }
        let position = self.records.get(&key).copied().flatten();
        Ok(position.and_then(|position| self.catalog.as_deref()?.get(position)))
    }

    pub fn resolve(
        &mut self,
        requested: &str,
        height: i64,
        bold: bool,
        charset: FontCharset,
    ) -> io::Result<(String, bool)> {
        let requested = if requested.is_empty() {
            DEFAULT_FACE
        } else {
            requested
        };
        let key = (requested.to_owned(), height, bold, charset);
        if let Some(mapped) = self.mapped.get(&key) {
            return Ok((mapped.clone(), true));
        }
        match self.require(requested) {
            Ok(()) => Ok((requested.to_owned(), false)),
            #[cfg(windows)]
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let selected = gdi::select_face(requested, height, bold, charset)?;
                self.require(&selected)?;
                if self.mapped.len() == 64 {
                    self.mapped.clear();
                }
                self.mapped.insert(key, selected.clone());
                Ok((selected, true))
            }
            Err(error) => Err(error),
        }
    }

    fn font(&mut self, name: &str) -> io::Result<&Font> {
        let name = if name.is_empty() { DEFAULT_FACE } else { name };
        let key = face_key(name);
        if !self.loaded.contains_key(&key) {
            if self.loaded.len() == 32 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "too many font faces in one render",
                ));
            }
            let Some((path, collection_index)) = self.index()?.get(&key) else {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("font face {name:?} is not installed in Windows Fonts"),
                ));
            };
            let settings = FontSettings {
                collection_index: *collection_index,
                ..FontSettings::default()
            };
            let font = Font::from_bytes(fs::read(path)?, settings).map_err(io::Error::other)?;
            self.loaded.insert(key.clone(), font);
        }
        self.loaded
            .get(&key)
            .ok_or_else(|| io::Error::other("font was not loaded"))
    }

    #[cfg(windows)]
    fn glyph(
        &mut self,
        request: &GlyphPaint<'_>,
        bytes: &[u8],
    ) -> io::Result<std::sync::Arc<glyph::MonoGlyph>> {
        let style = request.style;
        let version = request.version;
        let width = style.width;
        let height = version.raster_height(width, style.antialias);
        let key = GlyphKey {
            width,
            height,
            bold: style.bold,
            charset: version.charset(),
            bottom_up: matches!(version, TextVersion::V247 | TextVersion::V290),
            bytes: [bytes[0], bytes.get(1).copied().unwrap_or(0)],
        };
        if let Some(cached) = self
            .glyph_cache
            .glyphs
            .get(&style.face)
            .and_then(|face| face.get(&key))
        {
            return Ok(cached.clone());
        }
        let mask = std::sync::Arc::new(gdi::raster(
            &style.face,
            key.width,
            key.height,
            key.bold,
            key.charset,
            key.bottom_up,
            bytes,
        )?);
        if self.glyph_cache.bytes + mask.bits.len() > GLYPH_BYTES {
            self.glyph_cache = GlyphCache::default();
        }
        self.glyph_cache.bytes += mask.bits.len();
        self.glyph_cache
            .glyphs
            .entry(style.face.clone())
            .or_default()
            .insert(key, mask.clone());
        Ok(mask)
    }

    #[cfg(windows)]
    pub fn measure_first(
        &mut self,
        text: &[u8],
        request: GlyphPaint<'_>,
    ) -> io::Result<(i64, i64)> {
        request.check_size()?;
        // The engine measures the terminator of an empty text as one byte.
        let (glyph, length) = match glyph::next_char(before_nul(text)) {
            Some((bytes, length)) => (self.glyph(&request, &bytes[..length])?, length),
            None => (glyph::MonoGlyph::blank().into(), 1),
        };
        Ok(glyph.measure(
            request.version,
            request.version.measure_size(request.style),
            length,
            request.pitch,
        ))
    }

    #[cfg(windows)]
    pub fn draw_glyphs(
        &mut self,
        bitmap: &mut crate::Bitmap,
        mut text: &[u8],
        mut pen: (i64, i64),
        request: GlyphPaint<'_>,
    ) -> io::Result<()> {
        request.check_size()?;
        text = before_nul(text);
        if text.is_empty() {
            return Ok(());
        }
        let pixels = bitmap.pixels_mut()?;
        let style = request.style;
        while let Some((bytes, length)) = glyph::next_char(text) {
            let glyph = self.glyph(&request, &bytes[..length])?;
            let within = request.stamp(pixels, &glyph, pen);
            if within || request.version != TextVersion::V247 {
                let (advance, _) = glyph.measure(
                    request.version,
                    request.version.measure_size(style),
                    length,
                    request.pitch,
                );
                pen.0 = pen.0.saturating_add(advance);
            }
            text = text.get(length..).unwrap_or_default();
        }
        bitmap.mark_alpha();
        Ok(())
    }

    pub fn draw(
        &mut self,
        image: &mut Pixels,
        text: &str,
        position: (i64, i64),
        style: &TextStyle,
    ) -> io::Result<()> {
        let (start, top) = position;
        // The scripts draw some glyphs into an off-screen scratch position.
        if text.is_empty() || start >= i64::from(image.width()) || top >= i64::from(image.height())
        {
            return Ok(());
        }
        if ![style.width, style.height]
            .iter()
            .all(|size| (1..=256).contains(size))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "font size outside 1–256 pixels",
            ));
        }
        let font = self.font(&style.face)?;
        let height = style.height as f32;
        let scale_x = style.width as f32 / height;
        let ascent = font
            .horizontal_line_metrics(height)
            .map_or(height, |metrics| metrics.ascent)
            .ceil() as i64;
        let mut pen = start as f64;
        let mut row = top;
        for ch in text.chars() {
            if ch == '\n' {
                row = row.saturating_add(style.height);
                pen = start as f64;
                continue;
            }
            if ch.is_control()
                || row >= i64::from(image.height())
                || pen >= f64::from(image.width())
            {
                continue;
            }
            let (metrics, coverage) = font.rasterize(ch, height);
            let left = (pen + f64::from(metrics.xmin as f32 * scale_x)).floor() as i64;
            let y = row.saturating_add(ascent - i64::from(metrics.ymin) - metrics.height as i64);
            let glyph_width = (metrics.width as f32 * scale_x).ceil() as usize;
            let advance = metrics.advance_width * scale_x;
            if !style.compose {
                for py in row.max(0)
                    ..row
                        .saturating_add(style.height)
                        .min(i64::from(image.height()))
                {
                    for px in (pen as i64).max(0)
                        ..(pen + f64::from(advance))
                            .ceil()
                            .min(f64::from(image.width())) as i64
                    {
                        image.put_pixel(px as u32, py as u32, Pixel([0; 4]));
                    }
                }
            }
            for gy in 0..metrics.height {
                let py = y.saturating_add(gy as i64);
                if !(0..i64::from(image.height())).contains(&py) {
                    continue;
                }
                for gx in 0..glyph_width + usize::from(style.bold) {
                    let px = left.saturating_add(gx as i64);
                    if !(0..i64::from(image.width())).contains(&px) || glyph_width == 0 {
                        continue;
                    }
                    let alpha = |offset: usize| {
                        let sx = (offset as f32 / scale_x) as usize;
                        if sx < metrics.width {
                            coverage[gy * metrics.width + sx]
                        } else {
                            0
                        }
                    };
                    let mut amount = alpha(gx);
                    if style.bold && gx > 0 {
                        amount = amount.max(alpha(gx - 1));
                    }
                    if !style.antialias {
                        amount = if amount >= 128 { 255 } else { 0 };
                    }
                    let [r, g, b] = style.color_at(gy, metrics.height);
                    paint(
                        image.get_pixel_mut(px as u32, py as u32),
                        Pixel([r, g, b, amount]),
                        256,
                        Blend::Normal,
                    );
                }
            }
            pen += f64::from(advance);
        }
        Ok(())
    }
}

#[cfg(any(windows, test))]
fn before_nul(value: &[u8]) -> &[u8] {
    value.split(|&byte| byte == 0).next().unwrap_or_default()
}

fn face_key(name: &str) -> String {
    name.trim()
        .chars()
        .map(|ch| match ch {
            '\u{3000}' => ' ',
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(ch as u32 - 0xfee0).unwrap_or(ch),
            _ => ch,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn windows_font_directories(
    windows: Option<std::ffi::OsString>,
    local_app_data: Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    let windows = windows.map_or_else(|| PathBuf::from("C:/Windows"), PathBuf::from);
    let mut directories = vec![windows.join("Fonts")];
    if let Some(local) = local_app_data.filter(|local| !local.is_empty()) {
        directories.push(
            PathBuf::from(local)
                .join("Microsoft")
                .join("Windows")
                .join("Fonts"),
        );
    }
    directories
}

/// Indexes the family, full and typographic family names of every face in
/// the directories. The first file in directory and path order wins a name.
fn index_faces(directories: &[PathBuf]) -> io::Result<FaceIndex> {
    let mut index = FaceIndex::default();
    for directory in directories {
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let mut files = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ["ttf", "ttc", "otf", "otc"]
                        .iter()
                        .any(|suffix| ext.eq_ignore_ascii_case(suffix))
                })
            {
                files.push(path);
            }
        }
        files.sort_unstable();
        for path in files {
            if !path
                .metadata()
                .is_ok_and(|meta| meta.len() <= MAX_FACE_BYTES)
            {
                continue;
            }
            let Ok(data) = fs::read(&path) else {
                continue;
            };
            let face_count = ttf_parser::fonts_in_collection(&data).unwrap_or(1).min(256);
            for collection_index in 0..face_count {
                let Ok(face) = ttf_parser::Face::parse(&data, collection_index) else {
                    continue;
                };
                let file = (path.clone(), collection_index);
                if let Some(family) = listed_family(&face) {
                    index.families.insert(file.clone(), family);
                }
                for name in face.names() {
                    if matches!(
                        name.name_id,
                        name_id::FAMILY | name_id::FULL_NAME | name_id::TYPOGRAPHIC_FAMILY
                    ) && let Some(text) = name.to_string()
                    {
                        index
                            .files
                            .entry(face_key(&text))
                            .or_insert_with(|| file.clone());
                    }
                }
            }
        }
    }
    Ok(index)
}

/// Windows lists a family by its name in the system language and falls back
/// to the English name.
fn listed_family(face: &ttf_parser::Face<'_>) -> Option<String> {
    const JAPANESE: u16 = 0x411;
    const ENGLISH: u16 = 0x409;
    [JAPANESE, ENGLISH].into_iter().find_map(|language| {
        face.names()
            .into_iter()
            .filter(|name| {
                name.platform_id == ttf_parser::PlatformId::Windows
                    && name.language_id == language
                    && name.name_id == name_id::FAMILY
            })
            .find_map(|name| name.to_string())
    })
}

#[derive(Clone)]
pub struct TextStyle {
    pub face: String,
    pub width: i64,
    pub height: i64,
    pub color: [u8; 3],
    pub color2: Option<[u8; 3]>,
    pub gradient: u8,
    pub rotation: u8,
    pub bold: bool,
    pub antialias: bool,
    pub compose: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            face: String::new(),
            width: 16,
            height: 16,
            color: [255; 3],
            color2: Some([255; 3]),
            gradient: 0,
            rotation: 0,
            bold: false,
            antialias: false,
            compose: false,
        }
    }
}

impl TextStyle {
    fn color_at(&self, row: usize, height: usize) -> [u8; 3] {
        if self.gradient == 0 || height <= 1 {
            return self.color;
        }
        let total = height - 1;
        std::array::from_fn(|i| {
            ((usize::from(self.color[i]) * (total - row)
                + usize::from(self.color2.unwrap_or(self.color)[i]) * row)
                / total) as u8
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn indexes_the_font_folders_once_per_run() {
        let Some(windows) = std::env::var_os("WINDIR") else {
            return;
        };
        let installed = PathBuf::from(windows).join("Fonts").join("msgothic.ttc");
        if !installed.is_file() {
            return;
        }
        let folder =
            Folder(std::env::temp_dir().join(format!("yuris-fonts-{}", std::process::id())));
        fs::create_dir_all(&folder.0).unwrap();
        let mut fonts = Fonts::in_directories(vec![folder.0.clone()]);
        let missing = fonts.require("MS Gothic").unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        // A face added after the first lookup is not seen until the next run.
        fs::copy(&installed, folder.0.join("msgothic.ttc")).unwrap();
        assert!(fonts.require("MS Gothic").is_err());
        let mut fresh = Fonts::in_directories(vec![folder.0.clone()]);
        fresh.require("MS Gothic").unwrap();
        fresh.require("ＭＳ ゴシック").unwrap();
    }

    #[test]
    fn finds_the_record_of_a_face_by_its_installed_file() {
        let Some(windows) = std::env::var_os("WINDIR") else {
            return;
        };
        let installed = PathBuf::from(windows).join("Fonts").join("msgothic.ttc");
        if !installed.is_file() {
            return;
        }
        let folder =
            Folder(std::env::temp_dir().join(format!("yuris-records-{}", std::process::id())));
        fs::create_dir_all(&folder.0).unwrap();
        fs::copy(&installed, folder.0.join("msgothic.ttc")).unwrap();
        let mut fonts = Fonts::in_directories(vec![folder.0.clone()]).with_catalog(vec![
            FontEntry::ansi(b"System", b"Western", 2),
            FontEntry::ansi(b"MS UI Gothic", b"Western", 2),
            FontEntry::ansi(b"MS Gothic", b"Western", 1),
        ]);
        let name = |entry: Option<&FontEntry>| entry.map(|entry| entry.name.clone());
        // An English record stands for the Japanese name of the same face.
        assert_eq!(
            name(fonts.record_of("ＭＳ ゴシック").unwrap()),
            Some(b"MS Gothic".to_vec())
        );
        // Other faces of the same collection keep their own records.
        assert_eq!(
            name(fonts.record_of("MS UI Gothic").unwrap()),
            Some(b"MS UI Gothic".to_vec())
        );
        assert_eq!(fonts.record_of("ＭＳ Ｐゴシック").unwrap(), None);
        // A record whose face is not an installed file matches nothing.
        assert_eq!(fonts.record_of("System").unwrap(), None);
    }

    #[test]
    fn names_a_family_as_japanese_windows_does() {
        let file = |name: &str| (PathBuf::from(name), 0);
        let index = FaceIndex {
            files: [("ms gothic", "a"), ("microsoft yahei", "b")]
                .map(|(key, path)| (key.to_owned(), file(path)))
                .into(),
            families: [("a", "ＭＳ ゴシック"), ("b", "Microsoft YaHei")]
                .map(|(path, family)| (file(path), family.to_owned()))
                .into(),
        };
        for (name, expected) in [
            ("MS Gothic", Some("ＭＳ ゴシック")),
            ("@MS Gothic", Some("@ＭＳ ゴシック")),
            ("Microsoft YaHei", Some("Microsoft YaHei")),
            ("System", None),
        ] {
            assert_eq!(index.japanese_family(name).as_deref(), expected, "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn lists_ms_gothic_under_the_name_the_games_look_for() {
        let mut fonts = Fonts::windows();
        if fonts.require("MS Gothic").is_err() {
            eprintln!("skipped: MS Gothic is not installed");
            return;
        }
        let entries = fonts.catalog().unwrap().to_vec();
        let gothic: Vec<_> = entries
            .iter()
            .filter(|entry| entry.display_name().unwrap() == "ＭＳ ゴシック")
            .collect();
        assert!(gothic.iter().any(|entry| entry.language == 0));
        // CP932 for ＭＳ ゴシック.
        let bytes = b"\x82\x6c\x82\x72 \x83\x53\x83\x56\x83\x62\x83\x4e";
        assert!(gothic.iter().all(|entry| entry.name == bytes));
        assert!(gothic.iter().all(|entry| entry.pitch == 0));
        let mut ahead = Fonts::windows();
        ahead.read_ahead();
        assert!(ahead.catalog().unwrap() == entries);
        assert_eq!(ahead.index.is_some(), fonts.index.is_some());
        fonts.use_system_names();
        assert_eq!(fonts.catalog().unwrap().len(), entries.len());
    }

    #[cfg(windows)]
    #[test]
    fn names_a_font_height_that_gdi_cannot_take() {
        let mut fonts = Fonts::in_directories(Vec::new());
        let error = fonts
            .resolve("No Such Face", i64::MAX, false, FontCharset::Default)
            .unwrap_err();
        assert!(
            error.to_string().contains("does not fit a LOGFONT"),
            "{error}"
        );
    }

    #[cfg(windows)]
    fn gothic() -> TextStyle {
        TextStyle {
            face: DEFAULT_FACE.to_owned(),
            compose: true,
            antialias: true,
            ..TextStyle::default()
        }
    }

    #[cfg(windows)]
    #[test]
    fn text_that_ends_in_half_a_character_draws_it_and_stops() {
        let mut fonts = Fonts::in_directories(Vec::new());
        let style = gothic();
        for version in [TextVersion::V247, TextVersion::V290, TextVersion::V481] {
            let mut draw = |text: &[u8]| {
                let mut bitmap = crate::Bitmap::solid(64, 24, [0; 4]).unwrap();
                let paint = GlyphPaint {
                    style: &style,
                    version,
                    set: 0,
                    pitch: 0,
                };
                fonts.draw_glyphs(&mut bitmap, text, (2, 2), paint).unwrap();
                bitmap.pixels_mut().unwrap().clone()
            };
            let half = draw(&[b'A', 0x82]);
            // Nothing after the terminating zero is text.
            assert!(half == draw(&[b'A', 0x82, 0, b'B']));
            let letter = |pixels: Pixels| -> Vec<_> {
                let pixels = pixels.enumerate_pixels().filter(|pixel| pixel.0 < 10);
                pixels.map(|pixel| pixel.2.0).collect()
            };
            let single = letter(draw(b"A"));
            assert!(single.iter().any(|pixel| pixel[3] != 0));
            assert!(letter(half) == single);
        }
    }

    #[cfg(windows)]
    #[test]
    fn only_247_keeps_the_pen_at_a_character_outside_the_bitmap() {
        let mut fonts = Fonts::in_directories(Vec::new());
        let style = gothic();
        for (version, moves) in [
            (TextVersion::V247, false),
            (TextVersion::V290, true),
            (TextVersion::V481, true),
            (TextVersion::V500, true),
        ] {
            let mut draw = |text: &[u8], x| {
                let mut bitmap = crate::Bitmap::solid(64, 24, [0; 4]).unwrap();
                let paint = GlyphPaint {
                    style: &style,
                    version,
                    set: 0,
                    pitch: 0,
                };
                fonts.draw_glyphs(&mut bitmap, text, (x, 2), paint).unwrap();
                bitmap.pixels_mut().unwrap().clone()
            };
            let second = draw(b"B", 7);
            assert!(second.pixels().any(|pixel| pixel[3] != 0));
            let blank = draw(b"", 7);
            let expected = if moves { second } else { blank };
            assert!(draw(b"AB", -1) == expected, "{version:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn drawing_text_marks_an_opaque_bitmap_as_having_alpha() {
        let mut fonts = Fonts::in_directories(Vec::new());
        let style = gothic();
        let mut bitmap = crate::Bitmap::solid(32, 24, [1, 2, 3, 255]).unwrap();
        assert!(!bitmap.has_alpha());
        let paint = || GlyphPaint {
            style: &style,
            version: TextVersion::V481,
            set: 0,
            pitch: 0,
        };
        fonts
            .draw_glyphs(&mut bitmap, b"", (2, 2), paint())
            .unwrap();
        assert!(!bitmap.has_alpha());
        fonts
            .draw_glyphs(&mut bitmap, b"A", (2, 2), paint())
            .unwrap();
        let opaque = bitmap.pixels_mut().unwrap().pixels().all(|p| p[3] == 255);
        assert!(opaque && bitmap.has_alpha());
    }

    #[test]
    fn glyph_catalog_keeps_ansi_names_and_the_native_pitch_classification() {
        let japanese = b"\x93\xfa\x96\x7b\x8c\xea\0";
        let mixed = b"\x93\xfa\x96\x7b\x8c\xea!";
        for (bits, pitch) in [(0, 1), (1, 0), (2, 1), (3, -1)] {
            let entry = FontEntry::ansi(b"face\0padding", japanese, 0x20 | bits);
            assert_eq!(
                entry,
                FontEntry {
                    name: b"face".to_vec(),
                    language: 0,
                    pitch,
                    japanese: false,
                }
            );
            assert_eq!(FontEntry::ansi(b"face", mixed, bits).language, 1);
        }
    }

    #[test]
    fn searches_the_system_then_the_user_font_folder() {
        let directories = windows_font_directories(Some("W".into()), Some("L".into()));
        assert_eq!(
            directories,
            [
                PathBuf::from("W").join("Fonts"),
                PathBuf::from("L")
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            ]
        );
        assert_eq!(windows_font_directories(Some("W".into()), None).len(), 1);
    }
}
