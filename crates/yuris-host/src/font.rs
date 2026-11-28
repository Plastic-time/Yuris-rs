use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;

use fontdue::{Font, FontSettings};
use ttf_parser::name_id;

use crate::composite::paint;
use crate::{Blend, Pixel, Pixels};

const DEFAULT_FACE: &str = "MS Gothic";
const MAX_FACE_BYTES: u64 = 64 * 1024 * 1024;

#[cfg(windows)]
#[allow(unsafe_code)]
mod gdi;

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub enum FontCharset {
    Default,
    ShiftJis,
}

/// Where each installed face name lives: the font file and its index in a
/// collection.
type FaceIndex = BTreeMap<String, (PathBuf, u32)>;

pub struct Fonts {
    directories: Vec<PathBuf>,
    /// Built on the first lookup, so a missing face costs one scan per run.
    index: Option<FaceIndex>,
    loaded: BTreeMap<String, Font>,
    mapped: BTreeMap<(String, i64, bool, FontCharset), String>,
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
            index: None,
            loaded: BTreeMap::new(),
            mapped: BTreeMap::new(),
        }
    }

    pub fn require(&mut self, name: &str) -> io::Result<()> {
        self.font(name).map(|_| ())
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
            if self.index.is_none() {
                self.index = Some(index_faces(&self.directories)?);
            }
            let found = self.index.as_ref().and_then(|index| index.get(&key));
            let Some((path, collection_index)) = found else {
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
    let mut index = FaceIndex::new();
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
                for name in face.names() {
                    if matches!(
                        name.name_id,
                        name_id::FAMILY | name_id::FULL_NAME | name_id::TYPOGRAPHIC_FAMILY
                    ) && let Some(text) = name.to_string()
                    {
                        index
                            .entry(face_key(&text))
                            .or_insert_with(|| (path.clone(), collection_index));
                    }
                }
            }
        }
    }
    Ok(index)
}

#[derive(Clone)]
pub struct TextStyle {
    pub face: String,
    pub width: i64,
    pub height: i64,
    pub color: [u8; 3],
    pub color2: [u8; 3],
    pub gradient: bool,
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
            color2: [255; 3],
            gradient: false,
            bold: false,
            antialias: false,
            compose: false,
        }
    }
}

impl TextStyle {
    fn color_at(&self, row: usize, height: usize) -> [u8; 3] {
        if !self.gradient || height <= 1 {
            return self.color;
        }
        let total = height - 1;
        std::array::from_fn(|i| {
            ((usize::from(self.color[i]) * (total - row) + usize::from(self.color2[i]) * row)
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
