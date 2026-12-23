use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io;

use encoding_rs::SHIFT_JIS;
use yuris_core::vm::{SavedImage, Site, VisualCommand, cgact_field, cgact_operations};
use yuris_host::{
    Bitmap, BitmapFade, Blend, Blur5, Layer, PixelEffect, Pixels, Presenter, Rect, ResizeAxes,
    ResizeFilter, ResizePass, Scene, Stacking, Texture, dimensions, merge_native,
};

use super::Assets;
use super::text_window::TextWindow;
use crate::run::product::BlurVariant;
use crate::run::text_font::FontState;

const FIXED_RESIZE: [&[u8]; 6] = [b"FX", b"FX2", b"FSX", b"FY", b"FY2", b"FSY"];
const RECTANGLE: [&[u8]; 4] = [b"X", b"Y", b"X2", b"Y2"];

const CACHE_BYTES: usize = 48 * 1024 * 1024;
/// The Erewhon gallery shows a list of 801 small images.
const CACHE_IMAGES: usize = 4096;
const SCENE_BYTES: usize = 768 * 1024 * 1024;

pub(in crate::run) struct Graphics {
    pub scene: Scene,
    pub size: (i64, i64),
    /// Canvases of the other windows, by the layer set each one shows.
    pub secondary: BTreeMap<String, (i64, i64)>,
    root: String,
    pub fonts: FontState,
    pub text_window: TextWindow,
    pub stubs: BTreeMap<String, (Site, usize)>,
    cache: HashMap<Vec<u8>, Bitmap>,
    cache_bytes: usize,
    pub version: u32,
    blur_variant: Option<Option<BlurVariant>>,
    text_cross: Option<Option<bool>>,
    capture: Option<(String, i64)>,
    texture_backend: bool,
    error_flags: HashMap<Vec<u8>, u8>,
    /// 555 keeps the window bitmap and redraws only what changed.
    presenter: Option<Presenter>,
    draw_workers: usize,
}

/// 555 draws on min(cap, max(1, processors)) threads (0x4688f0-0x46892c).
/// The cap is 4, or 1 when yscfg.dat holds zero at offset 0x10 (0x46667d).
/// The engine keeps only the low byte of GetSystemInfo's processor count
/// and compares it as a signed byte, so a low byte of 0 or 128..=255 gives one.
pub(in crate::run) fn draw_workers(settings: Option<&[u8]>, processors: u32) -> usize {
    let cap = match settings.and_then(|settings| settings.get(0x10..0x14)) {
        Some([0, 0, 0, 0]) => 1,
        _ => 4,
    };
    let processors = i32::from(processors as u8 as i8);
    cap.min(processors.max(1)) as usize
}

impl Graphics {
    pub fn new(size: (i64, i64), substitutes: BTreeMap<String, String>) -> io::Result<Self> {
        dimensions(size.0, size.1)?;
        Ok(Self {
            scene: Scene::default(),
            size,
            secondary: BTreeMap::new(),
            root: String::new(),
            fonts: FontState::new(substitutes),
            text_window: TextWindow::new(),
            cache: HashMap::new(),
            cache_bytes: 0,
            stubs: BTreeMap::new(),
            version: 0,
            blur_variant: None,
            text_cross: None,
            capture: None,
            texture_backend: false,
            error_flags: HashMap::new(),
            presenter: None,
            // Until the host reports its settings and processors.
            draw_workers: draw_workers(None, 4),
        })
    }

    pub fn uses_texture_backend(&self) -> bool {
        self.texture_backend && self.version >= 481
    }

    /// The frame the window shows next.
    pub fn draw(&self) -> io::Result<Pixels> {
        match self.presenter() {
            Some(presenter) => presenter.frame(&self.scene, &self.root, self.size),
            None => self.scene.frame(&self.root, self.size, [0, 0, 0, 255]),
        }
    }

    /// The frame that `present` has just ended. A kept window bitmap is lent
    /// as it is.
    pub fn shown(&self) -> io::Result<Cow<'_, Pixels>> {
        match self
            .presenter()
            .and_then(|presenter| presenter.shown(self.size))
        {
            Some(canvas) => Ok(Cow::Borrowed(canvas)),
            None => self.draw().map(Cow::Owned),
        }
    }

    /// Ends a frame: a kept window bitmap takes the changes made since the
    /// last one. An error names `frame` and stops the run.
    pub fn present(&mut self, frame: impl std::fmt::Display) -> io::Result<()> {
        if !self.uses_texture_backend()
            && let Some(presenter) = &mut self.presenter
        {
            presenter
                .present(&self.scene, &self.root, self.size)
                .map_err(|error| {
                    io::Error::new(error.kind(), format!("cannot draw {frame}: {error}"))
                })?;
        }
        self.scene.presented();
        Ok(())
    }

    fn presenter(&self) -> Option<&Presenter> {
        self.presenter
            .as_ref()
            .filter(|_| !self.uses_texture_backend())
    }

    pub fn set_draw_workers(&mut self, workers: usize) {
        if self.draw_workers != workers {
            self.draw_workers = workers;
            self.presenter = (self.version == 555).then(|| Presenter::new(workers));
        }
    }

    /// How many drawing workers split 555's rows.
    pub fn workers(&self) -> usize {
        self.draw_workers
    }

    pub fn hit_main(
        &self,
        command: &VisualCommand<'_>,
        cursor: (i64, i64),
    ) -> io::Result<yuris_core::vm::VisualResult> {
        let id = command_id(command)?;
        let (name, number) = self.layer_key(&id, number(command, self.version));
        let pixel = self.scene.pixel_at(
            &self.root,
            &name,
            number.unwrap_or_default(),
            (
                int(command, b"SET").unwrap_or(cursor.0),
                int(command, b"SET2").unwrap_or(cursor.1),
            ),
        );
        Ok(yuris_core::vm::VisualResult::Integer(pixel.map_or(
            -1,
            |[r, g, b, a]| {
                if command.operand(b"ONMOUSE2").is_some() {
                    i64::from(a)
                } else {
                    i64::from(u32::from_be_bytes([0, r, g, b]))
                }
            },
        )))
    }

    pub fn native_text_frame(
        &mut self,
        clock_ms: i64,
        clicked: bool,
        skip: bool,
    ) -> io::Result<u8> {
        let paints = self.text_window.pending();
        let step =
            self.text_window
                .step(&mut self.scene, &mut self.fonts, clock_ms, clicked, skip)?;
        if paints {
            self.budget()?;
        }
        Ok(step)
    }

    pub fn script_version(&mut self, version: u32) {
        self.version = version;
        self.fonts.script_version(version);
        if let Some(state) = yuris_core::vm::NativeTextState::for_version(version) {
            self.text_window.script_version(version, state);
        }
        self.scene.version = version;
        if version != 555 {
            self.presenter = None;
        } else if self.presenter.is_none() {
            self.presenter = Some(Presenter::new(self.draw_workers));
        }
        self.scene.byte_masks = version == 247;
        self.scene.stacking = if matches!(version, 247 | 290) {
            Stacking::NewestBelow
        } else {
            Stacking::NewestAbove
        };
    }

    fn canvas(&self, id: &str) -> (i64, i64) {
        self.secondary
            .iter()
            .find(|(root, _)| id.starts_with(root.as_str()))
            .map_or(self.size, |(_, size)| *size)
    }

    pub fn layer_query(&self, name: &[u8], number: i64, which: &[u8]) -> io::Result<i64> {
        let id = id(name)?;
        let (id, alias) = self.layer_key(&id, (number != 0).then_some(number));
        let Some(layer) = self.scene.get(&id, alias.unwrap_or_default()) else {
            return Ok(0);
        };
        let size = layer
            .bitmap
            .as_ref()
            .map_or_else(|| self.canvas(&id), Bitmap::size);
        Ok(match which {
            b"EXIST" => 1,
            b"X" => layer.position.0,
            b"Y" => layer.position.1,
            b"SX" => layer.clip.0.unwrap_or(size.0),
            b"SY" => layer.clip.1.unwrap_or(size.1),
            b"E" => i64::from(layer.visible),
            b"A" => i64::from(layer.opacity),
            b"Z" => layer.z,
            b"LINT" => layer.user_integers[0],
            b"LINT2" => layer.user_integers[1],
            _ => {
                return Err(io::Error::other(format!(
                    "CGINFO {} is not a layer field the renderer tracks",
                    which.escape_ascii()
                )));
            }
        })
    }

    fn image_bitmap(&self, name: &[u8]) -> io::Result<&Bitmap> {
        let id = id(name)?;
        let (name, number) = self.layer_key(&id, None);
        let layer = self
            .scene
            .get(&name, number.unwrap_or_default())
            .ok_or_else(|| invalid("missing image save layer"))?;
        if layer.ymv.is_some() || layer.texture.is_some() || name.ends_with('/') {
            return Err(invalid("image save requires a plain bitmap"));
        }
        layer
            .bitmap
            .as_ref()
            .ok_or_else(|| invalid("image save requires a bitmap"))
    }

    pub fn export_image(
        &mut self,
        name: &[u8],
        output: impl std::io::Write,
        format: yuris_core::vm::ImageFormat,
        setting: u8,
    ) -> io::Result<()> {
        self.image_bitmap(name)?;
        let id = id(name)?;
        let (key, number) = self.layer_key(&id, None);
        let bitmap = self
            .scene
            .get_mut(&key, number.unwrap_or_default(), false)?
            .and_then(|layer| layer.bitmap.as_mut())
            .ok_or_else(|| invalid("missing export bitmap"))?;
        yuris_host::export_image(output, bitmap, format, setting)
    }

    pub fn capture_image(&self, name: &[u8]) -> io::Result<SavedImage> {
        let bitmap = self.image_bitmap(name)?;
        let (width, height) = bitmap.size();
        let width = u32::try_from(width).map_err(|_| invalid("saved image width"))?;
        let height = u32::try_from(height).map_err(|_| invalid("saved image height"))?;
        let mut image = SavedImage::new(width, height)?;
        match bitmap {
            Bitmap::Image { pixels, .. } => {
                let logical = pixels
                    .as_raw()
                    .get(..image.rgba.len())
                    .ok_or_else(|| invalid("image backing is shorter than its dimensions"))?;
                image.rgba.copy_from_slice(logical);
            }
            Bitmap::Solid { color, .. } => {
                for pixel in image.rgba.as_chunks_mut::<4>().0 {
                    pixel.copy_from_slice(color);
                }
            }
        }
        Ok(image)
    }

    pub fn restore_image(&mut self, name: &[u8], image: SavedImage) -> io::Result<()> {
        let id = id(name)?;
        let (name, number) = self.layer_key(&id, None);
        let number = number.unwrap_or_default();
        let old = self
            .scene
            .get(&name, number)
            .ok_or_else(|| invalid("missing image load layer"))?;
        if old.bitmap.is_none() || old.ymv.is_some() || old.texture.is_some() || name.ends_with('/')
        {
            return Err(invalid("image load requires a plain bitmap target"));
        }
        let pixels = Pixels::from_raw(image.width, image.height, image.rgba)
            .ok_or_else(|| invalid("saved image pixels"))?;
        let target = self
            .scene
            .get_mut(&name, number, false)?
            .ok_or_else(|| invalid("missing image load layer"))?;
        let previous = target
            .bitmap
            .replace(Bitmap::with_native_alpha(pixels, false));
        let budget = self.budget();
        let target = self
            .scene
            .get_mut(&name, number, false)?
            .ok_or_else(|| invalid("missing image load layer"))?;
        let replacement = std::mem::replace(&mut target.bitmap, previous);
        budget?;
        // A new node goes after existing equal-Z nodes; put alone keeps order.
        self.scene.remove(&name, Some(number));
        let layer = self
            .scene
            .get_mut(&name, number, true)?
            .ok_or_else(|| invalid("image layer insertion"))?;
        layer.bitmap = replacement;
        layer.z = 1;
        Ok(())
    }

    pub fn color_query(&self, cmd: &VisualCommand<'_>) -> io::Result<i64> {
        validate_layer_numbers(cmd, self.version)?;
        let id = command_id(cmd)?;
        let (name, number) = self.layer_key(&id, number(cmd, self.version));
        let Some(bitmap) = self
            .scene
            .get(&name, number.unwrap_or_default())
            .and_then(|layer| layer.bitmap.as_ref())
        else {
            return Ok(0);
        };
        let (Some(x), Some(y)) = (int(cmd, b"SET"), int(cmd, b"SET2")) else {
            return Err(io::Error::other("CGINFO COLOR requires SET and SET2"));
        };
        let (x, y) = (i64::from(x as i32), i64::from(y as i32));
        let (w, h) = bitmap.size();
        if !(0..w).contains(&x) || !(0..h).contains(&y) {
            return Ok(-1);
        }
        let [r, g, b, _] = match bitmap {
            Bitmap::Solid { color, .. } => *color,
            Bitmap::Image { pixels, .. } => pixels.get_pixel(x as u32, y as u32).0,
        };
        Ok(i64::from(u32::from_be_bytes([0, r, g, b])))
    }

    pub fn stub(&mut self, site: Site, name: impl Into<String>) {
        let (_, count) = self.stubs.entry(name.into()).or_insert((site, 0));
        *count += 1;
    }

    pub fn command(
        &mut self,
        site: Site,
        cmd: &VisualCommand<'_>,
        assets: &mut Assets,
    ) -> io::Result<()> {
        if matches!(cmd.name, b"CG" | b"CGACT" | b"CGEND" | b"CGINFO") {
            validate_layer_numbers(cmd, self.version)?;
        }
        let mut used: &[&[u8]] = &[];
        match cmd.name {
            b"ERROR" => {
                let mut used = vec![b"NO".as_slice(), b"SET"];
                for operand in &cmd.operands {
                    if let Some(command) = operand.name.strip_prefix(b"COM_") {
                        if command != b"ALIAS" {
                            let value = operand
                                .integer()
                                .ok_or_else(|| invalid("ERROR command flag requires an integer"))?;
                            self.error_flags.insert(command.to_vec(), value as u8);
                        }
                        used.push(operand.name);
                    }
                }
                self.unused(site, cmd, &used);
                return Ok(());
            }
            b"TEXT" | b"RETURNCODE" => {
                let used = self.text_window.command(cmd, &self.scene, &self.fonts)?;
                self.unused(site, cmd, &used);
                return Ok(());
            }
            b"CG" => {
                self.change(site, cmd, assets)?;
                let common: &[&[u8]] = &[
                    b"ID", b"NO", b"IDNO", b"FILE", b"X", b"Y", b"Z", b"A", b"E", b"SX", b"SY",
                    b"MODE", b"LINT", b"LINT2", b"MID", b"TID", b"TIDNO", b"TNO", b"T", b"TA",
                ];
                let modern: &[&[u8]] = &[
                    b"TEX",
                    b"FID",
                    b"F",
                    b"DXBUF",
                    b"DXDRAW",
                    b"TSX",
                    b"TSY",
                    b"MIPMAP",
                    b"FX",
                    b"FY",
                    b"FBX",
                    b"FBY",
                    b"FSX",
                    b"FSY",
                    b"FRX",
                    b"FRY",
                    b"FRZ",
                    b"FCX",
                    b"FCY",
                    b"FSD",
                    b"FMD",
                    b"FQU",
                    b"REMALLOC",
                ];
                let version = self.version;
                self.report_unused(site, cmd, |name| {
                    common.contains(&name)
                        || (version >= 481 && modern.contains(&name))
                        || (version == 247 && matches!(name, b"MNO" | b"ME" | b"MX" | b"MY"))
                });
                return Ok(());
            }
            b"CGEND" => {
                let id = command_id(cmd)?;
                let (key, number) = self.layer_key(&id, number(cmd, self.version));
                self.scene.remove(&key, number);
                if self
                    .capture
                    .as_ref()
                    .is_some_and(|(name, id)| self.scene.get(name, *id).is_none())
                {
                    self.capture = None;
                }
                used = &[b"ID", b"NO", b"IDNO"];
            }
            b"CGACT" => return self.act(site, cmd, assets),
            b"FONT" => {
                let used = self.fonts.command(cmd)?;
                self.unused(site, cmd, &used);
                return Ok(());
            }
            b"WINDOW" => {
                if int(cmd, b"NO").unwrap_or_default() != 0 {
                    self.stub(site, "WINDOW NO other than 0");
                    return Ok(());
                }
                if let Some(root) = raw(cmd, b"CGID") {
                    self.root = id(root)?;
                    if !self.root.is_empty() && !self.root.ends_with('/') {
                        self.root.push('/');
                    }
                }
                self.size = main_canvas(cmd, self.size)?;
                used = &[b"NO", b"CGID", b"SX", b"SY"];
            }
            b"SYSTEM" => {
                self.size = main_canvas(cmd, self.size)?;
                return Ok(());
            }
            _ => (),
        }
        self.unused(site, cmd, used);
        Ok(())
    }

    pub fn unused(&mut self, site: Site, cmd: &VisualCommand<'_>, used: &[&[u8]]) {
        let version = self.version;
        let text = cmd.name == b"CGACT"
            && cgact_operations(self.version, |field| cmd.operand(field).is_some())
                .prefix()
                .any(|op| op == b"TEXT");
        self.report_unused(site, cmd, |name| {
            used.contains(&name)
                || cmd.name == b"CGACT" && cgact_field(version, name)
                || text && matches!(name, b"SETSTR" | b"SET" | b"X" | b"Y")
        });
    }

    fn report_unused(&mut self, site: Site, cmd: &VisualCommand<'_>, used: impl Fn(&[u8]) -> bool) {
        for item in &cmd.operands {
            if !used(item.name) {
                self.stub(
                    site,
                    format!("{} {}", cmd.name.escape_ascii(), item.name.escape_ascii()),
                );
            }
        }
    }

    fn find_image(&mut self, asset: &[u8], assets: &mut Assets) -> io::Result<Bitmap> {
        let fills_transparent_rgb = matches!(self.version, 290 | 481 | 500 | 555);
        let empty = || {
            if fills_transparent_rgb {
                Ok(Bitmap::with_native_alpha(
                    yuris_host::surface(1, 1, [128, 128, 128, 0])?,
                    false,
                ))
            } else {
                Bitmap::solid(1, 1, [0, 0, 0, 255])
            }
        };
        if asset.is_empty() {
            return empty();
        }
        if let Some(cached) = self.cache.get(asset) {
            return Ok(cached.clone());
        }
        let bitmap = match assets.image(asset, self.version) {
            Ok(mut bitmap) => {
                let alpha = bitmap.has_alpha();
                if fills_transparent_rgb && alpha {
                    for pixel in bitmap
                        .pixels_mut()?
                        .pixels_mut()
                        .filter(|pixel| pixel[3] == 0)
                    {
                        pixel.0 = [128, 128, 128, 0];
                    }
                }
                bitmap.set_alpha(alpha);
                bitmap
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound && fills_transparent_rgb => {
                empty()?
            }
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("image {:?}: {error}", decode_text(asset)?),
                ));
            }
        };
        let (width, height) = bitmap.size();
        let bytes = (width * height * 4) as usize;
        if self.cache_bytes + bytes > CACHE_BYTES || self.cache.len() >= CACHE_IMAGES {
            self.cache.clear();
            self.cache_bytes = 0;
        }
        self.cache_bytes += bytes;
        self.cache.insert(asset.to_vec(), bitmap.clone());
        Ok(bitmap)
    }

    fn budget(&self) -> io::Result<()> {
        if self.scene.bitmaps_exceed(SCENE_BYTES) {
            return Err(invalid("graphics scene exceeds 768 MiB of backing pixels"));
        }
        Ok(())
    }

    fn change(
        &mut self,
        site: Site,
        cmd: &VisualCommand<'_>,
        assets: &mut Assets,
    ) -> io::Result<()> {
        let name = command_id(cmd)?;
        let (name, number) = self.layer_key(&name, number(cmd, self.version));
        let number = number.unwrap_or_default();
        let file = if cmd.operand(b"FILE").is_some() {
            Some(raw(cmd, b"FILE").ok_or_else(|| invalid("CG FILE needs a string"))?)
        } else {
            None
        };
        // IDNO forces the image selector. Without an existing node or an
        // allocation operand, the native handler consults COM_CG.
        if cmd.operand(b"IDNO").is_some()
            && file.is_none()
            && cmd.operand(b"RID").is_none()
            && self.scene.get(&name, number).is_none()
        {
            if self.error_flags.get(b"CG".as_slice()) == Some(&0) {
                return Ok(());
            }
            return Err(invalid(
                "CG IDNO refers to an absent layer without FILE or RID",
            ));
        }
        let clip = [b"SX".as_slice(), b"SY"].map(|key| int(cmd, key));
        let file_size = if file.is_some() && !name.ends_with('/') {
            match clip.map(|length| length.filter(|&length| length != -1)) {
                [None, None] => None,
                [Some(w), Some(h)] => Some((w, h)),
                _ => return Err(invalid("CG FILE requires SX and SY together")),
            }
        } else {
            None
        };
        let bitmap = file.map(|name| self.find_image(name, assets)).transpose()?;
        let mask_id = raw(cmd, b"MID").map(id).transpose()?;
        let mask = if self.version != 247 {
            mask_id
                .as_deref()
                .filter(|name| !name.is_empty())
                .and_then(|name| {
                    let (key, alias) = self.layer_key(name, None);
                    self.scene
                        .get(&key, alias.unwrap_or_default())
                        .and_then(|layer| layer.bitmap.clone())
                })
        } else {
            None
        };
        let legacy_mask =
            if self.version == 247 && (mask_id.is_some() || cmd.operand(b"MNO").is_some()) {
                // A number alone selects the empty name (247 `0x412c79`).
                let name = mask_id.as_deref().unwrap_or_default();
                let (key, slot) = self.layer_key(name, int(cmd, b"MNO"));
                Some((!key.is_empty()).then(|| (key.to_string(), slot.unwrap_or_default())))
            } else {
                None
            };
        let transition_name = raw(cmd, b"TID").map(id).transpose()?;
        let transition_name = transition_name.or_else(|| {
            (matches!(self.version, 247 | 290) && int(cmd, b"TNO").is_some()).then(String::new)
        });
        let transition_id = transition_name.map(|name| {
            let number = match self.version {
                247 | 290 => int(cmd, b"TNO"),
                481 | 555 => int(cmd, b"TIDNO"),
                _ => None,
            };
            let (key, slot) = self.layer_key(&name, number);
            (!key.is_empty()).then(|| (key.to_string(), slot.unwrap_or_default()))
        });
        let texture_target = raw(cmd, b"FID").map(id).transpose()?.map(|name| {
            let (key, slot) = self.layer_key(&name, None);
            (!key.is_empty()).then(|| (key.to_string(), slot.unwrap_or_default()))
        });
        let raw_mode = int(cmd, b"MODE").map(|mode| mode as i8);
        let mode = raw_mode.and_then(|mode| Blend::from_mode(i64::from(mode)));
        let create =
            file.is_some() || name.ends_with('/') && clip.into_iter().any(|part| part.is_some());
        let texture_backend = self.uses_texture_backend();
        let upload =
            texture_backend && matches!(self.version, 481 | 555) && int(cmd, b"TEX") == Some(1);
        let mut unsupported_mode = raw_mode.is_some() && mode.is_none();
        let mut restack = false;
        let same_z_restacks = self.scene.stacking == Stacking::NewestAbove;
        if let Some(layer) = self.scene.get_mut(&name, number, create)? {
            if bitmap.is_some() || mask.is_some() {
                let mut image = bitmap.or_else(|| layer.bitmap.clone());
                if let Some(bitmap) = &mut image {
                    if let Some(mask) = &mask {
                        bitmap.replace_alpha(mask)?;
                    }
                    if let Some((w, h)) = file_size {
                        *bitmap = bitmap.on_canvas(Rect::new(0, 0, w, h), [0, 0, 0, 255])?;
                    }
                }
                layer.bitmap = image;
            }
            if let Some(key) = transition_id {
                layer.transition.mask = key;
            }
            if self.version == 247 {
                if let Some(binding) = legacy_mask {
                    layer.dib_mask.id = binding;
                }
                if let Some(enabled) = int(cmd, b"ME") {
                    layer.dib_mask.enabled = enabled as i8 == 1;
                }
                layer.dib_mask.offset.0 =
                    update(cmd, b"MX", i64::from(layer.dib_mask.offset.0))? as i32;
                layer.dib_mask.offset.1 =
                    update(cmd, b"MY", i64::from(layer.dib_mask.offset.1))? as i32;
            }
            layer.transition.progress =
                update(cmd, b"T", i64::from(layer.transition.progress))?.clamp(0, 256) as u16;
            if let Some(precision) = int(cmd, b"TA") {
                layer.transition.precision = precision as i16;
            }
            if self.version >= 481 {
                layer.remalloc =
                    update(cmd, b"REMALLOC", i64::from(layer.remalloc))?.clamp(0, 1) == 1;
                if upload && let Some(bitmap) = &layer.bitmap {
                    let texture = Texture::upload(bitmap);
                    layer.transform.center = texture.initial_center();
                    layer.texture = Some(texture);
                    layer.transition.texture.enabled = true;
                }
                if let Some(target) = texture_target {
                    layer.transition.texture.target = target;
                }
                layer.transition.texture.progress =
                    update(cmd, b"F", i64::from(layer.transition.texture.progress))?.clamp(0, 256)
                        as u16;
            }
            layer_position(layer, cmd, self.version)?;
            if cmd.operand(b"Z").is_some() {
                let z = update(cmd, b"Z", layer.z)?;
                // 481 and 555 insert the layer again even for the same Z.
                // 247 keeps its place unless Z changes.
                restack = z != layer.z || same_z_restacks;
                layer.z = z;
            }
            layer.opacity = update(cmd, b"A", i64::from(layer.opacity))?.clamp(0, 256) as u16;
            layer.visible = update(cmd, b"E", i64::from(layer.visible))? != 0;
            layer.user_integers[0] = update(cmd, b"LINT", layer.user_integers[0])?;
            layer.user_integers[1] = update(cmd, b"LINT2", layer.user_integers[1])?;
            if let Some(mode) = mode {
                layer.blend = mode;
            }
            if raw_mode.is_some() {
                layer.texture_mode = raw_mode;
                unsupported_mode &= layer.texture.is_none();
            }
            if name.ends_with('/') {
                layer.clip.0 = clip[0].or(layer.clip.0);
                layer.clip.1 = clip[1].or(layer.clip.1);
            }
            match int(cmd, b"DXBUF").filter(|_| self.version >= 481) {
                Some(1) => self.capture = Some((name.to_string(), number)),
                Some(0) => self.capture = None,
                _ => (),
            }
        }
        if unsupported_mode {
            self.stub(site, "CG MODE outside supported blend modes");
        }
        if restack {
            self.scene.restack(&name, number);
        }
        if texture_backend && cmd.operand(b"DXDRAW").is_some() {
            self.capture_frame(&name, number)?;
        }
        if file.is_some() || mask.is_some() || upload {
            self.budget()?;
        }
        Ok(())
    }

    fn capture_frame(&mut self, id: &str, number: i64) -> io::Result<()> {
        if self.version == 500 {
            if let Some(layer) = self.scene.get(id, number) {
                let image = self.scene.copy_texture(layer, self.size)?;
                if let Some(layer) = self.scene.get_mut(id, number, false)? {
                    layer.bitmap = Some(image.into());
                }
            }
        } else if let Some((target, slot)) = &self.capture {
            let size = self
                .scene
                .get(target, *slot)
                .and_then(|layer| layer.bitmap.as_ref())
                .map(Bitmap::size);
            if size == Some(self.size) {
                let image = self.scene.texture_frame(&self.root, self.size)?;
                if let Some(layer) = self.scene.get_mut(target, *slot, false)? {
                    layer.bitmap = Some(image.into());
                }
            }
        }
        self.budget()
    }

    fn fade_bitmaps(
        &mut self,
        site: Site,
        cmd: &VisualCommand<'_>,
        op: &[u8],
        first: (&str, i64),
        second: Option<(&str, i64)>,
    ) -> io::Result<()> {
        let named = |field: &[u8], number: Option<i64>| {
            let value = raw(cmd, field).or_else(|| {
                (matches!(self.version, 247 | 290) && number.is_some()).then_some(b"".as_slice())
            });
            let name = id(value.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("CGACT {} needs {}", op.escape_ascii(), field.escape_ascii()),
                )
            })?)?;
            let (key, alias) = self.layer_key(&name, number);
            Ok::<_, io::Error>((key.to_string(), alias.unwrap_or_default()))
        };
        let masked = op == b"TRANSITION2";
        if self.version == 555 && masked {
            // Every named source exists by now. Only the absence of all of
            // them is an error (Drapri `0x427f5f-0x427f7e`, `0x427f6a`).
            if second.is_none() {
                return Err(invalid("CGACT TRANSITION2 requires an additional source"));
            }
            return Ok(());
        }
        let first = (first.0.to_owned(), first.1);
        let second = second.ok_or_else(|| invalid("CGACT TRANSITION requires ID2"))?;
        let second = (second.0.to_owned(), second.1);
        let third = named(b"ID3", int(cmd, b"IDNO3").or_else(|| int(cmd, b"NO3")))?;
        let destination = if masked {
            named(b"ID4", int(cmd, b"IDNO4").or_else(|| int(cmd, b"NO4")))?
        } else {
            third.clone()
        };
        let bitmap = |(name, number): &(String, i64)| {
            self.scene
                .get(name, *number)
                .and_then(|layer| layer.bitmap.clone())
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "CGACT {} needs a bitmap at {name:?}, NO={number}",
                            op.escape_ascii()
                        ),
                    )
                })
        };
        let first = bitmap(&first)?;
        let second = bitmap(&second)?;
        let level = int(cmd, b"SET").unwrap_or_default().min(255);
        let mask;
        let fade = if masked {
            mask = bitmap(&third)?;
            BitmapFade::Masked {
                mask: &mask,
                level: u8::try_from(level)
                    .map_err(|_| invalid("CGACT TRANSITION2 SET must be nonnegative"))?,
                precision: int(cmd, b"SET2").unwrap_or_default() as i32,
            }
        } else {
            if level < -1 {
                return Err(invalid("CGACT TRANSITION SET must be at least -1"));
            }
            BitmapFade::Crossfade(level as i16)
        };
        let mut result = bitmap(&destination)?;
        let origin = (
            int(cmd, b"X").unwrap_or_default(),
            int(cmd, b"Y").unwrap_or_default(),
        );
        if !result.apply_fade(&first, &second, origin, fade)? {
            self.stub(site, "CGACT TRANSITION reads past the end of a source");
        }
        if let Some(layer) = self.scene.get_mut(&destination.0, destination.1, false)? {
            layer.bitmap = Some(result);
        }
        let mut used = vec![
            op, b"ID", b"NO", b"IDNO", b"ID2", b"NO2", b"IDNO2", b"ID3", b"NO3", b"IDNO3", b"SET",
            b"X", b"Y",
        ];
        if masked {
            used.extend([b"ID4".as_slice(), b"NO4", b"IDNO4", b"SET2"]);
        }
        self.unused(site, cmd, &used);
        self.budget()
    }

    /// Creates the other images a CGACT names. The handler does this before
    /// it selects an operation (555 `0x4290d9`, `0x42907f` and `0x429027`).
    fn ensure_others(&mut self, cmd: &VisualCommand<'_>) -> io::Result<()> {
        let legacy = matches!(self.version, 247 | 290);
        let fields: [(&[u8], &[u8]); 3] = match self.version {
            247 | 290 => [(b"ID2", b"NO2"), (b"ID3", b"NO3"), (b"ID4", b"NO4")],
            481 | 555 => [(b"ID2", b"IDNO2"), (b"ID3", b"IDNO3"), (b"ID4", b"IDNO4")],
            _ => [(b"ID2", b""), (b"ID3", b""), (b"ID4", b"")],
        };
        let supplied = |&(name, number): &(&[u8], &[u8])| {
            cmd.operand(name).is_some() || legacy && int(cmd, number).is_some()
        };
        let count = fields.iter().rposition(supplied).map_or(0, |last| last + 1);
        for field in &fields[..count] {
            if legacy && !supplied(field) {
                continue;
            }
            let name = raw(cmd, field.0).map(id).transpose()?.unwrap_or_default();
            let (key, number) = self.layer_key(&name, int(cmd, field.1));
            if key.ends_with('/') {
                return Err(invalid("CGACT destination names a group"));
            }
            let (key, number) = (key.into_owned(), number.unwrap_or_default());
            self.scene.get_mut(&key, number, true)?;
        }
        Ok(())
    }

    fn act(&mut self, site: Site, cmd: &VisualCommand<'_>, assets: &Assets) -> io::Result<()> {
        let src_id = command_id(cmd)?;
        let (src_id, src_number) = self.layer_key(&src_id, number(cmd, self.version));
        let src_number = src_number.unwrap_or_default();
        let dst_id = raw(cmd, b"ID2").map(id).transpose()?.or_else(|| {
            let supplied = if matches!(self.version, 247 | 290) {
                int(cmd, b"NO2").is_some()
            } else {
                // A later name makes the modern builds resolve ID2 as well.
                cmd.operand(b"ID3").is_some() || cmd.operand(b"ID4").is_some()
            };
            supplied.then(String::new)
        });
        let named_destination = dst_id.is_some();
        let (dst_id, dst_number) = if let Some(name) = dst_id.as_deref() {
            self.layer_key(name, int(cmd, b"IDNO2").or_else(|| int(cmd, b"NO2")))
        } else {
            (src_id.clone(), Some(src_number))
        };
        let dst_number = dst_number.unwrap_or_default();
        for op in [b"TRANSITION".as_slice(), b"TRANSITION2", b"BLUR5"] {
            if cgact_field(self.version, op)
                && let Some(value) = int(cmd, op)
                && !matches!(value, 0 | 1)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("CGACT {} expects 0 or 1 (got {value})", op.escape_ascii()),
                ));
            }
        }
        // Nothing happens without the image, not even a font bank change
        // (555 `0x426199`, 481 `0x42bddd`, 500 `0x424168`, 290 `0x41be5b`,
        // 247 `0x417c38`).
        let requested = cgact_operations(self.version, |field| cmd.operand(field).is_some());
        // The native W0 root has a backing bitmap. Our implicit main group
        // has no node, so resolve this software copy directly from its children.
        let main_copy = !self.uses_texture_backend()
            && src_id.is_empty()
            && raw(cmd, b"ID").is_some_and(|name| !name.is_empty())
            && matches!(requested.terminal, Some(b"COPY" | b"COPY2"))
            && requested.prefix().next().is_none();
        if !main_copy && self.scene.get(&src_id, src_number).is_none() {
            return Ok(());
        }
        self.ensure_others(cmd)?;
        let operations = self.fonts.start_cgact(cmd)?;
        if operations.prefix().any(|op| op == b"TEXT") {
            self.draw_text(
                site,
                cmd,
                assets,
                &src_id,
                src_number,
                vec![b"TEXT", b"ID", b"ID2", b"NO", b"NO2", b"IDNO", b"IDNO2"],
            )?;
            if raw(cmd, b"SETSTR").is_none() {
                // The handler returns before any later operation and keeps
                // the bank (555 `0x427d35`, 481 `0x42d98d`, 500 `0x42566b`).
                self.stub(site, "CGACT TEXT without SETSTR");
                return Ok(());
            }
        }
        let Some(op) = operations.terminal else {
            self.fonts.finish_cgact(operations);
            self.unused(
                site,
                cmd,
                &[b"ID", b"ID2", b"NO", b"NO2", b"IDNO", b"IDNO2", b"SET"],
            );
            return Ok(());
        };
        if matches!(op, b"TRANSITION" | b"TRANSITION2") {
            return self.fade_bitmaps(
                site,
                cmd,
                op,
                (&src_id, src_number),
                named_destination.then_some((&dst_id, dst_number)),
            );
        }
        let mut used: Vec<&[u8]> = vec![op, b"ID", b"ID2", b"NO", b"NO2", b"IDNO", b"IDNO2"];
        if self.version == 481 {
            used.push(b"ROTATION2");
        }
        let Some(mut source) = self
            .scene
            .get(&src_id, src_number)
            .cloned()
            .or_else(|| main_copy.then(Layer::default))
        else {
            return Ok(());
        };
        if !named_destination && matches!(op, b"SWAP" | b"SWAP2" | b"COPY" | b"COPY2") {
            return Err(invalid("CGACT COPY and SWAP require ID2"));
        }
        let destination = self.scene.get(&dst_id, dst_number).cloned();
        if matches!(op, b"TEXCOPY" | b"TEXSSCOPY") {
            if !self.uses_texture_backend() {
                self.unused(site, cmd, &used);
                return Ok(());
            }
            if op == b"TEXCOPY" {
                if let Some(mut dest) = destination {
                    if dest.texture.is_some()
                        && let (Some(src), Some(target)) = (&source.bitmap, &dest.bitmap)
                    {
                        dest.texture = Some(Texture::copy_from(src, target.size())?);
                    }
                    self.scene.put(&dst_id, dst_number, dest)?;
                }
            } else {
                let image = self.scene.copy_texture(&source, self.size)?;
                let mut dest = destination.unwrap_or_default();
                dest.set_resized_bitmap(image.into(), false, true)?;
                self.scene.put(&dst_id, dst_number, dest)?;
            }
            self.unused(site, cmd, &used);
            return self.budget();
        }
        if matches!(op, b"SWAP" | b"SWAP2") {
            self.scene.swap(
                (&src_id, src_number),
                (&dst_id, dst_number),
                op == b"SWAP2",
                self.version,
            )?;
            self.unused(site, cmd, &used);
            return Ok(());
        }
        let mut bitmap = if main_copy {
            if self.root.is_empty() {
                // Only the 555 rows keep state between frames.
                if let Some(presenter) = &mut self.presenter {
                    presenter.refresh(&self.scene, &self.root, self.size)?;
                }
                self.shown()?.into_owned().into()
            } else {
                self.scene.copy_group("", self.size, self.size)?.into()
            }
        } else if let Some(bitmap) = source.bitmap.take() {
            bitmap
        } else if src_id.ends_with('/') && matches!(op, b"COPY" | b"COPY2") {
            let canvas = self.canvas(&src_id);
            let size = (
                source.clip.0.unwrap_or(canvas.0),
                source.clip.1.unwrap_or(canvas.1),
            );
            self.scene.copy_group(&src_id, size, canvas)?.into()
        } else {
            return Ok(());
        };
        let mut result = if op == b"COPY" {
            let mut copied = source.clone();
            copied.ymv = destination.as_ref().and_then(|layer| layer.ymv.clone());
            // Z belongs to the list node. COPY changes only the image object.
            if let Some(layer) = &destination {
                copied.z = layer.z;
            }
            copied
        } else {
            destination.unwrap_or_default()
        };
        let (w, h) = bitmap.size();
        // 555 redraws what changed, and compares the bitmaps to find it.
        let tracks_changes = self.version == 555;
        let param = |name| int(cmd, name).unwrap_or_default();
        let area = clamped_region(cmd, w, h);
        match op {
            b"COPY" | b"COPY2" => {
                used.extend([b"X".as_slice(), b"Y", b"X2", b"Y2"]);
                if area.left <= area.right && area.top <= area.bottom {
                    bitmap = bitmap.cropped(area)?;
                } else {
                    self.stub(site, "CGACT empty copy area");
                    return Ok(());
                }
            }
            b"SIZE" | b"SIZE2" | b"SIZE3" | b"SIZE4" | b"SIZE5" => {
                used.extend([b"SX".as_slice(), b"SY", b"X", b"Y", b"X2", b"Y2"]);
                let axes = if self.version >= 481 {
                    used.extend(FIXED_RESIZE);
                    resize_axes(cmd, w, h)
                } else {
                    integer_resize_axes(cmd, w, h, self.version == 247)
                };
                let size = (i64::from(axes.x[2] / 100), i64::from(axes.y[2] / 100));
                if !(1..=8192).contains(&size.0) || !(1..=8192).contains(&size.1) {
                    self.stub(site, "CGACT empty resize area");
                    return Ok(());
                }
                // The commands share one byte-sized worker selector. The
                // latter four add their SET-independent mode byte to a base.
                let value = param(op) as u8;
                let mode = match op {
                    b"SIZE" => 0x0a,
                    b"SIZE2" => value.wrapping_add(0x14),
                    b"SIZE3" => value.wrapping_add(0x1e),
                    b"SIZE4" => value.wrapping_add(0x28),
                    _ => value.wrapping_add(0x32),
                };
                let backing = result.resize_backing(size, named_destination);
                let pass = ResizePass::for_host();
                let output = match mode {
                    0x0a => bitmap.resized_nearest(axes, self.version),
                    0x15 => match self.version {
                        500 => bitmap.resized_fixed_500(axes, pass),
                        247 | 290 => bitmap.resized_legacy(axes, self.version, pass),
                        _ => bitmap.resized_fixed(axes, pass),
                    },
                    _ => {
                        let filter = match mode {
                            0x16 if self.version == 247 => ResizeFilter::Size2Alt,
                            0x1f => ResizeFilter::Size3,
                            0x20 if self.version == 247 => ResizeFilter::Size3Alt,
                            0x29 if self.version != 247 => ResizeFilter::Size4(1),
                            0x2a..=0x2c if matches!(self.version, 290 | 500) => {
                                ResizeFilter::Size4(i64::from(mode - 0x28))
                            }
                            0x33 if self.version != 247 => ResizeFilter::Size5,
                            _ => ResizeFilter::Unwritten,
                        };
                        bitmap.resampled_with_backing(axes, filter, self.version, backing)
                    }
                };
                match output {
                    Ok(image) => bitmap = image,
                    Err(error) if error.kind() == io::ErrorKind::Unsupported => {
                        self.stub(site, error.to_string());
                        return Ok(());
                    }
                    Err(error) => return Err(error),
                }
                if self.version == 247
                    && bitmap.has_alpha()
                    && backing.is_some_and(|old| !old.has_alpha())
                {
                    // The DIB row worker writes RGB before finding that
                    // the reused destination has no inverse-alpha plane.
                    for pixel in bitmap.pixels_mut()?.pixels_mut() {
                        pixel[3] = 255;
                    }
                    bitmap.set_alpha(false);
                }
            }
            b"ROTATION" | b"ROTATION2" => {
                if RECTANGLE.into_iter().any(|key| cmd.operand(key).is_some()) {
                    return Err(invalid("CGACT ROTATION requires the whole bitmap"));
                }
                used.push(b"SET");
                let backing = result.bitmap.as_ref().filter(|_| named_destination);
                let angle = param(b"SET");
                let output = if op == b"ROTATION2" {
                    bitmap.rotated_bilinear(angle, self.version, backing)
                } else {
                    bitmap.rotated_with_backing(
                        i64::from(param(op) as i8),
                        angle,
                        self.version,
                        backing,
                    )
                };
                match output {
                    Ok(image) => bitmap = image,
                    Err(error) if error.kind() == io::ErrorKind::Unsupported => {
                        self.stub(site, error.to_string());
                        return Ok(());
                    }
                    Err(error) => return Err(error),
                }
            }
            b"RESIZE" => {
                used.extend([
                    b"X".as_slice(),
                    b"Y",
                    b"X2",
                    b"Y2",
                    b"LEFT",
                    b"TOP",
                    b"RIGHT",
                    b"BOTTOM",
                ]);
                let [left, top, right, bottom] = [
                    (b"LEFT".as_slice(), b"X".as_slice()),
                    (b"TOP", b"Y"),
                    (b"RIGHT", b"X2"),
                    (b"BOTTOM", b"Y2"),
                ]
                .map(|(name, original)| int(cmd, name).unwrap_or_else(|| param(original)));
                let area = Rect {
                    left: left.saturating_neg(),
                    top: top.saturating_neg(),
                    right: w.saturating_add(right),
                    bottom: h.saturating_add(bottom),
                };
                if area.left >= area.right || area.top >= area.bottom {
                    self.stub(site, "CGACT empty resize area");
                    return Ok(());
                }
                bitmap = if matches!(self.version, 290 | 481 | 500 | 555) {
                    let mut resized = bitmap.on_canvas(area, [128, 128, 128, 0])?;
                    if matches!(self.version, 290 | 500) {
                        resized.set_alpha(bitmap.has_alpha());
                    }
                    resized
                } else {
                    bitmap.cropped(area)?
                };
            }
            b"REVERSE" => {
                used.extend(RECTANGLE);
                bitmap = bitmap.cropped(area)?;
                for pixel in bitmap.pixels_mut()?.pixels_mut() {
                    pixel.0[..3]
                        .iter_mut()
                        .for_each(|channel| *channel = 255 - *channel);
                }
            }
            b"RECTPAINT" if self.version == 247 => {
                used.extend([b"SET".as_slice(), b"X", b"Y", b"X2", b"Y2"]);
                let set = param(b"SET");
                let [r, g, b] = rgb(set);
                let marked = bitmap.has_alpha();
                let alpha = if marked { 255 - (set >> 24) as u8 } else { 255 };
                let width = area.right.saturating_sub(area.left);
                let height = area.bottom.saturating_sub(area.top);
                // The engine's allocation fails for a negative extent.
                let pixels = yuris_host::surface(width, height, [r, g, b, alpha])?;
                bitmap = Bitmap::with_native_alpha(pixels, marked);
            }
            b"RECTPAINT" | b"RECTPAINT2" | b"RECTPAINT3" => {
                used.extend([b"SET".as_slice(), b"X", b"Y", b"X2", b"Y2"]);
                let set = param(b"SET");
                let [r, g, b] = rgb(set);
                let rgba = [r, g, b, (set >> 24) as u8];
                let change = |old: &mut [u8; 4]| match op {
                    b"RECTPAINT" => *old = [r, g, b, 255],
                    b"RECTPAINT2" => old[3] = set as u8,
                    _ => *old = rgba,
                };
                let whole = (area.left, area.top, area.right, area.bottom) == (0, 0, w, h);
                let value = if op == b"RECTPAINT2" {
                    set as u8
                } else {
                    rgba[3]
                };
                // Alpha 255 clears the flag only when it fills the bitmap.
                let alpha = match op {
                    b"RECTPAINT" => bitmap.has_alpha(),
                    _ => value != 255 || !whole,
                };
                let flat = match &bitmap {
                    Bitmap::Solid { color, .. } => Some(*color),
                    _ if op == b"RECTPAINT3" => Some(rgba),
                    _ => None,
                };
                let flat = flat.filter(|_| whole).map(|mut color| {
                    change(&mut color);
                    color
                });
                if let Some(color) = flat.filter(|color| (color[3] != 255) == alpha) {
                    bitmap = Bitmap::solid(w, h, color)?;
                } else {
                    if !named_destination && !tracks_changes {
                        result.bitmap = None;
                        self.scene.release_bitmap(&dst_id, dst_number);
                    }
                    let pixels = bitmap.pixels_mut()?.as_chunks_mut().0;
                    if area.left < area.right {
                        let columns = area.left as usize..area.right as usize;
                        for y in area.top..area.bottom {
                            let row = y as usize * w as usize;
                            pixels[row + columns.start..row + columns.end]
                                .iter_mut()
                                .for_each(change);
                        }
                    }
                    bitmap.set_alpha(alpha);
                }
            }
            b"SAIDO" | b"MEIDO" | b"AKARUSA" | b"MOSAIC" | b"BLUR6" | b"GRADATION" => {
                used.extend(RECTANGLE);
                used.push(b"SET");
                let set = param(b"SET") as u32;
                let effect = match op {
                    b"GRADATION" => {
                        used.push(b"SET2");
                        PixelEffect::Gradation {
                            start: set as i32,
                            end: param(b"SET2") as i32,
                        }
                    }
                    b"MEIDO" => {
                        if set > 0xff_ffff {
                            return Err(invalid("CGACT MEIDO SET must fit in RGB"));
                        }
                        PixelEffect::Meido(rgb(i64::from(set)))
                    }
                    _ => {
                        if set > 256 {
                            return Err(invalid("CGACT pixel effect SET must be in 0..=256"));
                        }
                        let level = set as u16;
                        match op {
                            b"SAIDO" => PixelEffect::Saido(level),
                            b"AKARUSA" => PixelEffect::Akarusa(level),
                            b"BLUR6" => PixelEffect::Blur6(level),
                            _ => {
                                if RECTANGLE.into_iter().any(|key| cmd.operand(key).is_some()) {
                                    return Err(invalid("CGACT MOSAIC requires the whole bitmap"));
                                }
                                PixelEffect::Mosaic {
                                    size: level,
                                    bottom_up: matches!(self.version, 247 | 290),
                                }
                            }
                        }
                    }
                };
                bitmap = bitmap.apply_native_pixel_effect(
                    area,
                    effect,
                    self.version,
                    named_destination,
                )?;
                if op == b"GRADATION"
                    && named_destination
                    && let Some(original) = self.scene.get_mut(&src_id, src_number, false)?
                    && let Some(original) = original.bitmap.as_mut()
                {
                    if matches!(original, Bitmap::Solid { .. }) {
                        original.pixels_mut()?;
                    }
                    original.mark_alpha();
                }
            }
            b"MERGE" | b"MERGE2" => {
                used.extend([b"X".as_slice(), b"Y"]);
                if let Some(mut base) = result.bitmap.take() {
                    // A message merges every character onto a layer as large
                    // as the window.
                    if !tracks_changes {
                        self.scene.release_bitmap(&dst_id, dst_number);
                    }
                    merge_native(
                        &mut base,
                        &bitmap,
                        (i64::from(param(b"X") as i32), i64::from(param(b"Y") as i32)),
                        source.opacity,
                        (op == b"MERGE2").then_some(result.opacity),
                        self.version,
                        source.blend,
                    )?;
                    bitmap = base;
                }
            }
            b"BLUR5" => {
                used.extend([b"SET".as_slice(), b"SET2", b"X", b"Y", b"X2", b"Y2"]);
                let radius = param(b"SET") as u32;
                if radius > 256 {
                    return Err(invalid("CGACT BLUR5 SET must be in 0..=256"));
                }
                let rgb = rgb(param(b"SET2"));
                let variant = if self.version == 481 && rgb == [0; 3] {
                    // All three observed 481 workers use the same weights
                    // and write black when SET2 is zero.
                    Some(BlurVariant::BlackBox)
                } else if let Some(variant) = self.blur_variant {
                    variant
                } else {
                    let variant = assets.engine_behaviors(self.version)?.blur;
                    self.blur_variant = Some(variant);
                    variant
                };
                let kernel = match variant {
                    Some(BlurVariant::ColouredBox) => Blur5::Box(rgb),
                    Some(BlurVariant::BlackBox) => Blur5::Box([0; 3]),
                    Some(BlurVariant::Weighted) => Blur5::Weighted,
                    None => {
                        self.stub(site, "CGACT BLUR5 without an identified engine worker");
                        self.unused(site, cmd, &used);
                        return Ok(());
                    }
                };
                bitmap = bitmap.blur5(area, radius, kernel)?;
            }
            _ => {
                self.stub(
                    site,
                    format!("CGACT {} is not implemented", op.escape_ascii()),
                );
                self.unused(site, cmd, &used);
                return Ok(());
            }
        }
        if matches!(op, b"SIZE" | b"SIZE2" | b"SIZE3" | b"SIZE4" | b"SIZE5") {
            let keep_flag = matches!(self.version, 290 | 481 | 500);
            result.set_resized_bitmap(bitmap, keep_flag, named_destination)?;
        } else {
            result.bitmap = Some(bitmap);
        }
        self.scene.put(&dst_id, dst_number, result)?;
        self.budget()?;
        self.unused(site, cmd, &used);
        Ok(())
    }

    fn draw_text(
        &mut self,
        site: Site,
        cmd: &VisualCommand<'_>,
        assets: &Assets,
        id: &str,
        number: i64,
        mut used: Vec<&[u8]>,
    ) -> io::Result<()> {
        used.extend([b"SETSTR".as_slice(), b"SET", b"X", b"Y"]);
        if matches!(self.version, 481 | 500 | 555) {
            used.push(b"BNO");
        }
        self.unused(site, cmd, &used);
        let text = raw(cmd, b"SETSTR").unwrap_or_default();
        let empty = text.first().is_none_or(|&byte| byte == 0);
        if empty && self.version != 247 {
            return Ok(());
        }
        let Some(layer) = self.scene.get_mut(id, number, false)? else {
            return Ok(());
        };
        let Some(bitmap) = &mut layer.bitmap else {
            return Ok(());
        };
        if self.version == 247 {
            // The 247 engine does this before it reads SETSTR.
            bitmap.open_alpha()?;
            if empty {
                return self.budget();
            }
        }
        let set = int(cmd, b"SET").unwrap_or(0) as i32;
        let mut cross = false;
        let mut guessed = false;
        if self.version == 555 && set != 0 && set < 11 {
            let profile = match self.text_cross {
                Some(profile) => profile,
                None => {
                    let profile = assets.engine_behaviors(self.version)?.text_cross;
                    self.text_cross = Some(profile);
                    profile
                }
            };
            cross = profile.unwrap_or_default();
            guessed = profile.is_none();
        }
        self.fonts.draw(bitmap, cmd, cross)?;
        if guessed {
            self.stub(
                site,
                "CGACT TEXT outline guessed for an unidentified 555 engine",
            );
        }
        self.budget()
    }

    pub fn layer_key<'a>(&self, name: &'a str, number: Option<i64>) -> (Cow<'a, str>, Option<i64>) {
        // The native handlers append even zero. Scene's public zero means
        // an already resolved name, so preserve that suffix in the string.
        if let Some(number) = number
            && (number == 0 || name.is_empty() || name.ends_with('/'))
        {
            return (Cow::Owned(format!("{name}.{number}")), None);
        }
        (Cow::Borrowed(name), number)
    }
}

pub(in crate::run) fn decode_text(bytes: &[u8]) -> io::Result<std::borrow::Cow<'_, str>> {
    SHIFT_JIS
        .decode_without_bom_handling_and_without_replacement(bytes)
        .ok_or_else(|| invalid("invalid Shift-JIS in graphics operand"))
}

pub(in crate::run) fn id(raw: &[u8]) -> io::Result<String> {
    if raw.is_ascii() {
        let name = yuris_host::main_layer_name(raw);
        // A prefix written with backslashes takes the slower way.
        if !name.starts_with(b":") {
            let name = name.iter().map(|&byte| match byte {
                b'\\' => '/',
                _ => char::from(byte.to_ascii_lowercase()),
            });
            return Ok(name.collect());
        }
    }
    let decoded = decode_text(raw)?.replace('\\', "/").to_ascii_lowercase();
    Ok(
        std::str::from_utf8(yuris_host::main_layer_name(decoded.as_bytes()))
            .expect("removing an ASCII prefix preserves UTF-8")
            .to_owned(),
    )
}

pub(in crate::run) fn command_id(cmd: &VisualCommand<'_>) -> io::Result<String> {
    id(raw(cmd, b"ID").ok_or_else(|| invalid("graphics operation requires ID"))?)
}

pub(in crate::run) fn number(cmd: &VisualCommand<'_>, version: u32) -> Option<i64> {
    if cmd.name == b"CGINFO" && matches!(version, 481 | 500 | 555) {
        int(cmd, b"IDNO")
    } else {
        int(cmd, b"IDNO").or_else(|| int(cmd, b"NO"))
    }
}

fn validate_layer_numbers(cmd: &VisualCommand<'_>, version: u32) -> io::Result<()> {
    for operand in &cmd.operands {
        let minimum = match (version, operand.name) {
            (247 | 290, b"NO" | b"NO2" | b"TNO" | b"MNO") => Some(1),
            (481 | 555, b"IDNO" | b"IDNO2" | b"IDNO3" | b"IDNO4") => Some(0),
            (555, b"NO") if cmd.name == b"CGINFO" => Some(0),
            _ => None,
        };
        if let Some(minimum) = minimum
            && operand.integer().is_none_or(|number| number < minimum)
        {
            return Err(invalid("graphics layer number range"));
        }
    }
    Ok(())
}

pub(in crate::run) fn int(cmd: &VisualCommand<'_>, name: &[u8]) -> Option<i64> {
    cmd.operand(name).and_then(|operand| operand.integer())
}

pub(in crate::run) fn raw<'a>(cmd: &'a VisualCommand<'_>, name: &[u8]) -> Option<&'a [u8]> {
    cmd.operand(name).and_then(|operand| operand.text())
}

/// The main canvas after a command. `WINDOW NO=0` and `SYSTEM` resize it.
pub(in crate::run) fn main_canvas(
    cmd: &VisualCommand<'_>,
    old: (i64, i64),
) -> io::Result<(i64, i64)> {
    if !matches!(cmd.name, b"WINDOW" | b"SYSTEM") || int(cmd, b"NO").unwrap_or_default() != 0 {
        return Ok(old);
    }
    let size = (
        int(cmd, b"SX").unwrap_or(old.0),
        int(cmd, b"SY").unwrap_or(old.1),
    );
    dimensions(size.0, size.1)?;
    Ok(size)
}

fn update(cmd: &VisualCommand<'_>, name: &[u8], old: i64) -> io::Result<i64> {
    let Some(operand) = cmd.operand(name) else {
        return Ok(old);
    };
    let value = operand
        .integer()
        .ok_or_else(|| invalid("graphics property requires an integer value"))?;
    Ok(match operand.assignment {
        0 => value,
        1 => old.saturating_add(value),
        2 => old.saturating_sub(value),
        _ => return Err(invalid("unsupported graphics property assignment")),
    })
}

fn layer_position(layer: &mut Layer, cmd: &VisualCommand<'_>, version: u32) -> io::Result<()> {
    let old = layer.position;
    layer.position = (update(cmd, b"X", old.0)?, update(cmd, b"Y", old.1)?);
    if version < 481 {
        return Ok(());
    }

    let transform = &mut layer.transform;
    if layer.position.0 != old.0 {
        transform.position.0 = layer.position.0.wrapping_mul(100);
    }
    if layer.position.1 != old.1 {
        transform.position.1 = layer.position.1.wrapping_mul(100);
    }
    if cmd.operand(b"FX").is_some() {
        transform.position.0 = update(cmd, b"FX", transform.position.0)?;
        layer.position.0 = transform.position.0 / 100;
    }
    if cmd.operand(b"FY").is_some() {
        transform.position.1 = update(cmd, b"FY", transform.position.1)?;
        layer.position.1 = transform.position.1 / 100;
    }
    let scale = if version == 500 {
        [b"FSX", b"FSY"]
    } else {
        [b"FBX", b"FBY"]
    };
    transform.scale = (
        update(cmd, scale[0], transform.scale.0)?,
        update(cmd, scale[1], transform.scale.1)?,
    );
    transform.center = (
        update(cmd, b"FCX", transform.center.0)?,
        update(cmd, b"FCY", transform.center.1)?,
    );
    for (angle, field) in transform.rotation.iter_mut().zip([b"FRX", b"FRY", b"FRZ"]) {
        if cmd.operand(field).is_some() {
            *angle = update(cmd, field, *angle as i64)? as f32;
        }
    }
    layer.texture_saturation =
        update(cmd, b"FSD", i64::from(layer.texture_saturation))?.clamp(0, 256) as u16;
    layer.texture_modulation =
        update(cmd, b"FMD", i64::from(layer.texture_modulation))?.clamp(0, 0x100_0000) as u32;
    if let Some(quality) = int(cmd, b"FQU") {
        layer.texture_quality = quality as i8;
    }
    Ok(())
}

fn resize_axes(cmd: &VisualCommand<'_>, width: i64, height: i64) -> ResizeAxes {
    let mut axes = integer_resize_axes(cmd, width, height, false);
    for (length, field) in axes.x.iter_mut().chain(axes.y.iter_mut()).zip(FIXED_RESIZE) {
        if let Some(value) = int(cmd, field) {
            *length = value as i32;
        }
    }
    axes
}

/// 247 moves each endpoint into the bitmap (Four-leaf `0x417e13–0x417ec0`).
/// 290 and later leave the SIZE family alone (Eroge `0x41c1d5–0x41c24a`).
fn integer_resize_axes(
    cmd: &VisualCommand<'_>,
    width: i64,
    height: i64,
    inside: bool,
) -> ResizeAxes {
    let axis = |names: [&[u8]; 3], defaults: [i64; 3]| {
        std::array::from_fn(|i| {
            let mut value = int(cmd, names[i]).unwrap_or(defaults[i]) as i32;
            if inside && i < 2 {
                value = value.min(defaults[1] as i32).max(0);
            }
            value.wrapping_mul(100)
        })
    };
    ResizeAxes {
        x: axis([b"X", b"X2", b"SX"], [0, width - 1, 0]),
        y: axis([b"Y", b"Y2", b"SY"], [0, height - 1, 0]),
    }
}

fn clamped_region(cmd: &VisualCommand<'_>, width: i64, height: i64) -> Rect {
    if width == 0 || height == 0 {
        return Rect::new(0, 0, 0, 0);
    }
    let endpoint = |name, default: i64, length: i64| {
        let value = int(cmd, name).map_or(default, |value| i64::from(value as i32));
        value.clamp(0, length - 1)
    };
    Rect {
        left: endpoint(b"X", 0, width),
        top: endpoint(b"Y", 0, height),
        right: endpoint(b"X2", width - 1, width) + 1,
        bottom: endpoint(b"Y2", height - 1, height) + 1,
    }
}

fn rgb(color: i64) -> [u8; 3] {
    [(color >> 16) as u8, (color >> 8) as u8, color as u8]
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    mod cgact;
    use super::*;
    use yuris_core::vm::{VisualOperand, VisualResult};

    mod ymv;

    const SITE: Site = Site {
        script: 0,
        offset: 0,
        line: 0,
        opcode: 0,
    };

    // 0x46667d caps the drawing threads at one when the 32-bit value at 0x10
    // of yscfg.dat is 0. 0x4688f0-0x46892c then takes min(cap, max(1, processors)),
    // with the processor count read as a signed byte.
    #[test]
    fn layer_names_fold_ascii_like_decoded_text() {
        for (raw, expected) in [
            (b"BT.OFF.1".as_slice(), "bt.off.1"),
            (b"UI\\Menu/A", "ui/menu/a"),
            (b":/W0/Back", "back"),
            (b":\\w0\\Back", "back"),
            (b":/w1/Back", ":/w1/back"),
            (b"", ""),
        ] {
            assert_eq!(id(raw).unwrap(), expected);
        }
    }

    #[test]
    fn drawing_workers_follow_the_settings_and_processor_count() {
        let mut settings = vec![0xff; 0x20];
        for (processors, workers) in [
            (1, 1),
            (2, 2),
            (3, 3),
            (4, 4),
            (16, 4),
            (127, 4),
            (128, 1),
            (256, 1),
            (260, 4),
        ] {
            assert_eq!(draw_workers(None, processors), workers, "{processors}");
            assert_eq!(
                draw_workers(Some(&settings), processors),
                workers,
                "{processors}"
            );
        }
        assert_eq!(draw_workers(Some(&settings[..0x12]), 8), 4);
        // The test reads the whole word.
        for byte in 0x10..0x14 {
            settings[0x10..0x14].fill(0);
            settings[byte] = 1;
            assert_eq!(draw_workers(Some(&settings), 8), 4, "{byte:#x}");
        }
        settings[0x10..0x14].fill(0);
        for processors in [1, 2, 8, 128] {
            assert_eq!(draw_workers(Some(&settings), processors), 1, "{processors}");
        }
    }

    #[test]
    fn a_frame_that_cannot_be_drawn_is_named_in_the_error() {
        let mut bench = Bench::new(555);
        let scene = &mut bench.graphics.scene;
        let set = scene.get_mut("mask/", 0, true).unwrap().unwrap();
        set.visible = false;
        // Drawing the set as a mask would exceed the scratch pixel limit.
        set.clip = (Some(7000), Some(7000));
        let member = scene.get_mut("mask/dot", 0, true).unwrap().unwrap();
        member.bitmap = Some(Bitmap::solid(1, 1, [0, 0, 255, 255]).unwrap());
        let fade = scene.get_mut("fade", 0, true).unwrap().unwrap();
        fade.bitmap = Some(Bitmap::solid(1, 1, [9, 9, 9, 255]).unwrap());
        fade.transition.mask = Some(("mask/".into(), 0));
        fade.transition.progress = 128;
        let error = bench.graphics.present("frame 7").unwrap_err();
        assert_eq!(
            error.to_string(),
            "cannot draw frame 7: layer-set mask exceeds the scratch pixel limit"
        );
    }

    #[test]
    fn layer_numbers_distinguish_missing_zero_and_literal_names() {
        for version in [481, 555] {
            let mut bench = Bench::new(version);
            for (name, x) in [("x", 11), ("x.0", 23), ("x.00", 37), ("x.0.2", 41)] {
                bench.put(name, 0, [0; 4]);
                bench.layer(name).position.0 = x;
            }
            bench.cg(&[("ID", "x")], &[("IDNO", 0), ("X", 53)]).unwrap();
            assert_eq!(bench.layer("x").position.0, 11);
            assert_eq!(bench.layer("x.0").position.0, 53);
            assert_eq!(bench.layer("x.00").position.0, 37);
            bench
                .cg(&[("ID", "x.0")], &[("IDNO", 2), ("X", 67)])
                .unwrap();
            assert_eq!(bench.layer("x.0.2").position.0, 67);
            bench.run(b"CGEND", &[("ID", "x")], &[]).unwrap();
            assert!(bench.graphics.scene.get("x", 0).is_none());
            assert!(bench.graphics.scene.get("x.0", 0).is_some());
            bench.run(b"CGEND", &[("ID", "x")], &[("IDNO", 0)]).unwrap();
            assert!(bench.graphics.scene.get("x.0", 0).is_none());
            assert!(bench.graphics.scene.get("x.00", 0).is_some());
        }
    }

    #[test]
    fn layer_numbers_keep_transition_zero_and_selector_presence() {
        for version in [481, 555] {
            let mut bench = Bench::new(version);
            bench.put("a", 0, [0; 4]);
            bench
                .cg(&[("ID", "a"), ("TID", "m")], &[("TIDNO", 0)])
                .unwrap();
            assert_eq!(bench.layer("a").transition.mask, Some(("m.0".into(), 0)));
            bench.cg(&[("ID", "a")], &[("TIDNO", 9)]).unwrap();
            assert_eq!(bench.layer("a").transition.mask, Some(("m.0".into(), 0)));
            bench
                .cg(&[("ID", "a"), ("TID", "m")], &[("TIDNO", i64::MIN)])
                .unwrap();
            assert_eq!(
                bench.layer("a").transition.mask,
                Some(("m".into(), i64::MIN))
            );
            bench
                .run(
                    b"CGACT",
                    &[("ID", "a")],
                    &[("IDNO2", 0), ("SIZE", 1), ("SX", 2), ("SY", 1)],
                )
                .unwrap();
            assert!(bench.graphics.scene.get("a.0", 0).is_none());
            assert!(
                bench
                    .run(b"CGACT", &[("ID", "a")], &[("IDNO2", -1)])
                    .is_err()
            );
            bench.put("b.0", 0, [1; 4]);
            bench
                .run(
                    b"CGACT",
                    &[("ID", "a"), ("ID2", "b")],
                    &[("IDNO2", 0), ("SIZE", 1), ("SX", 2), ("SY", 1)],
                )
                .unwrap();
            assert_eq!(bench.row("b.0", 0), [[0; 4]; 2]);
        }
    }

    #[test]
    fn layer_numbers_keep_legacy_guards_and_no3_zero_exception() {
        for version in [247, 290] {
            let mut bench = Bench::new(version);
            bench.put("a", 0, [0; 4]);
            for command in [b"CG".as_slice(), b"CGACT", b"CGEND"] {
                assert!(bench.run(command, &[("ID", "a")], &[("NO", 0)]).is_err());
            }
            assert!(bench.cg(&[("ID", "a")], &[("TNO", 0)]).is_err());
            assert!(bench.cg(&[("ID", "a")], &[("MNO", 0)]).is_err());
            assert!(bench.run(b"CGACT", &[("ID", "a")], &[("NO2", 0)]).is_err());
            bench.cg(&[("ID", "a")], &[("TNO", 3)]).unwrap();
            assert_eq!(bench.layer("a").transition.mask, Some((".3".into(), 0)));
        }
        let mut bench = Bench::new(290);
        bench.put("a", 0, [255, 0, 0, 255]);
        bench.put("b", 0, [0, 255, 0, 255]);
        bench.put("c.0", 0, [0; 4]);
        bench
            .run(
                b"CGACT",
                &[("ID", "a"), ("ID2", "b"), ("ID3", "c")],
                &[("NO3", 0), ("TRANSITION", 1), ("SET", 0)],
            )
            .unwrap();
        // 290 0x427aeb..0x427afa uses SET+1 as the second weight:
        // at SET=0 the first red byte is (255 * 255) >> 8 = 254.
        assert_eq!(bench.row("c.0", 0), [[254, 0, 0, 255]; 2]);
    }

    #[test]
    fn layer_numbers_have_a_lower_bound_in_every_field() {
        for (version, command, fields) in [
            (
                481,
                b"CGACT".as_slice(),
                &["IDNO", "IDNO2", "IDNO3", "IDNO4"][..],
            ),
            (555, b"CGACT", &["IDNO", "IDNO2", "IDNO3", "IDNO4"]),
            (555, b"CGINFO", &["IDNO", "NO"]),
        ] {
            for field in fields {
                for (value, valid) in [(-1, false), (0, true)] {
                    let operand =
                        VisualOperand::new(field.as_bytes(), VisualResult::Integer(value));
                    let command = VisualCommand {
                        name: command,
                        operands: vec![operand],
                    };
                    let result = validate_layer_numbers(&command, version);
                    assert_eq!(result.is_ok(), valid, "{version} {field} {value}");
                }
            }
        }
    }

    #[test]
    fn cgact_without_id2_writes_the_numbered_source_itself() {
        for (version, field) in [(290, "NO"), (481, "IDNO"), (555, "IDNO")] {
            let mut bench = Bench::new(version);
            bench.put("a", 0, [61, 113, 191, 255]);
            bench.put("a", 3, [11, 23, 47, 255]);
            bench
                .run(
                    b"CGACT",
                    &[("ID", "a")],
                    &[(field, 3), ("RECTPAINT", 1), ("SET", 0x305070)],
                )
                .unwrap();
            assert_eq!(bench.row("a", 0), [[61, 113, 191, 255]; 2], "{version}");
            assert_ne!(bench.row("a", 3), [[11, 23, 47, 255]; 2], "{version}");
        }
    }

    #[test]
    fn a_247_mask_number_alone_selects_the_empty_name() {
        for (name, number, expected) in [
            (None, Some(3), Some((".3".to_owned(), 0))),
            (Some(""), Some(3), Some((".3".to_owned(), 0))),
            (Some(""), None, None),
            (Some("m"), Some(3), Some(("m".to_owned(), 3))),
        ] {
            let mut bench = Bench::new(247);
            bench.put("a", 0, [1, 2, 3, 255]);
            let mut names = vec![("ID", "a")];
            names.extend(name.map(|name| ("MID", name)));
            let numbers: Vec<_> = number.map(|number| ("MNO", number)).into_iter().collect();
            bench.cg(&names, &numbers).unwrap();
            assert_eq!(bench.layer("a").dib_mask.id, expected, "{name:?}");
        }
    }

    #[test]
    fn layer_numbers_do_not_treat_info_no_as_idno() {
        let mut graphics = Graphics::new((4, 4), BTreeMap::new()).unwrap();
        graphics.script_version(555);
        for (name, red) in [("x", 17), ("x.2", 53)] {
            graphics
                .scene
                .get_mut(name, 0, true)
                .unwrap()
                .unwrap()
                .bitmap = Some(Bitmap::solid(1, 1, [red, 0, 0, 255]).unwrap());
        }
        let query = VisualCommand {
            name: b"CGINFO",
            operands: vec![
                VisualOperand::new(b"ID", VisualResult::Text(b"x".to_vec())),
                VisualOperand::new(b"NO", VisualResult::Integer(2)),
                VisualOperand::new(b"SET", VisualResult::Integer(0)),
                VisualOperand::new(b"SET2", VisualResult::Integer(0)),
            ],
        };
        assert_eq!(graphics.color_query(&query).unwrap(), 17 << 16);
    }

    #[test]
    fn c3_color_queries_use_the_cpu_bitmap_alias_and_signed_local_coordinates() {
        let mut graphics = Graphics::new((17, 11), BTreeMap::new()).unwrap();
        graphics.script_version(555);
        let mut image = yuris_host::surface(3, 5, [17, 31, 79, 0]).unwrap();
        image.get_pixel_mut(1, 3).0 = [53, 97, 193, 0];
        let layer = graphics.scene.get_mut("sample", 7, true).unwrap().unwrap();
        layer.bitmap = Some(image.into());
        layer.texture = Some(Texture::upload(
            &Bitmap::solid(3, 5, [223, 3, 5, 255]).unwrap(),
        ));
        layer.visible = false;
        layer.position = (83, -37);
        layer.opacity = 0;
        layer.clip = (Some(0), Some(0));
        let query = |name: &str, x: i64, y: i64| VisualCommand {
            name: b"CGINFO",
            operands: vec![
                VisualOperand::new(b"ID", VisualResult::Text(name.as_bytes().to_vec())),
                VisualOperand::new(b"IDNO", VisualResult::Integer(7)),
                VisualOperand::new(b"SET", VisualResult::Integer(x)),
                VisualOperand::new(b"SET2", VisualResult::Integer(y)),
            ],
        };
        assert_eq!(
            graphics.color_query(&query("sample", 1, 3)).unwrap(),
            0x3561c1
        );
        assert_eq!(
            graphics
                .color_query(&query("sample", 0x1_0000_0001, 3))
                .unwrap(),
            0x3561c1
        );
        for (x, y) in [(-1, 0), (3, 0), (0, 5), (0x8000_0000, 0)] {
            assert_eq!(graphics.color_query(&query("sample", x, y)).unwrap(), -1);
        }
        assert_eq!(graphics.color_query(&query("absent", 1, 3)).unwrap(), 0);
        let mut alias = query("sample.7", 1, 3);
        alias.operands.retain(|operand| operand.name != b"IDNO");
        graphics.version = 290;
        assert_eq!(graphics.color_query(&alias).unwrap(), 0x3561c1);
    }

    #[test]
    fn c3_error_configures_the_native_command_byte_without_affecting_other_commands() {
        // Drapri 0x42397e forces the image selector when IDNO is present.
        // A missing node without FILE/RID then checks COM_CG at 0x425026.
        for version in [481, 555] {
            let mut bench = Bench::new(version);
            let cg = |bench: &mut Bench| bench.run(b"CG", &[("ID", "absent")], &[("IDNO", 1)]);
            assert!(cg(&mut bench).is_err());
            bench.run(b"ERROR", &[], &[("COM_CG", 256)]).unwrap();
            cg(&mut bench).unwrap();
            assert!(bench.graphics.scene.get("absent", 1).is_none());
            // The engine returns before it can create a group (0x425035).
            let size = [("IDNO", 1), ("SX", 8), ("SY", 8)];
            bench.run(b"CG", &[("ID", "group/")], &size).unwrap();
            assert_eq!(bench.graphics.scene.layers().count(), 0);
            bench
                .run(b"ERROR", &[], &[("COM_FPS", 1), ("NO", 3), ("SET", 1)])
                .unwrap();
            cg(&mut bench).unwrap();
            bench.run(b"ERROR", &[], &[("COM_CG", 257)]).unwrap();
            assert!(cg(&mut bench).is_err());
            bench.run(b"ERROR", &[], &[("COM_CG", -256)]).unwrap();
            if version == 555 {
                bench.run(b"ERROR", &[], &[("COM_ALIAS", 1)]).unwrap();
            }
            cg(&mut bench).unwrap();
            assert!(bench.stubs().is_empty());
        }
    }

    fn texel(bitmap: &Bitmap, x: u32, y: u32) -> [u8; 4] {
        bitmap.clone().pixels_mut().unwrap().get_pixel(x, y).0
    }

    struct Bench {
        graphics: Graphics,
        assets: Assets,
    }

    impl Bench {
        fn new(version: u32) -> Self {
            let mut graphics = Graphics::new((64, 48), BTreeMap::new()).unwrap();
            graphics.script_version(version);
            let assets = Assets::new(&std::env::temp_dir()).unwrap();
            Self { graphics, assets }
        }

        fn run(
            &mut self,
            name: &[u8],
            text: &[(&str, &str)],
            numbers: &[(&str, i64)],
        ) -> io::Result<()> {
            let text = text.iter().map(|(key, value)| {
                VisualOperand::new(
                    key.as_bytes(),
                    VisualResult::Text(value.as_bytes().to_vec()),
                )
            });
            let numbers = numbers.iter().map(|(key, value)| {
                VisualOperand::new(key.as_bytes(), VisualResult::Integer(*value))
            });
            let command = VisualCommand {
                name,
                operands: text.chain(numbers).collect(),
            };
            self.graphics.command(SITE, &command, &mut self.assets)
        }

        fn cg(&mut self, text: &[(&str, &str)], numbers: &[(&str, i64)]) -> io::Result<()> {
            self.run(b"CG", text, numbers)
        }

        fn stubs(&self) -> Vec<&str> {
            self.graphics.stubs.keys().map(String::as_str).collect()
        }

        fn layer(&mut self, name: &str) -> &mut yuris_host::Layer {
            self.graphics.scene.get_mut(name, 0, true).unwrap().unwrap()
        }
    }

    #[test]
    fn a_screen_shake_moves_a_copy_of_the_main_canvas_over_the_scene() {
        for version in [247, 290, 481, 500, 555] {
            let mut bench = Bench::new(version);
            bench.graphics.size = (4, 1);
            bench.put("background", 0, [17, 29, 53, 255]);
            bench.put("foreground", 0, [83, 143, 197, 255]);
            bench.layer("background").position = (1, 0);
            bench.layer("foreground").position = (2, 0);
            bench.layer("foreground").z = 2;
            bench
                .cg(&[("ID", "temp"), ("FILE", "")], &[("Z", 999_999_999)])
                .unwrap();
            bench
                .run(
                    b"CGACT",
                    &[("ID", ":/W0/"), ("ID2", "temp")],
                    &[("COPY", 1)],
                )
                .unwrap();
            let copy = bench.layer("temp");
            assert!(copy.visible, "{version}");
            assert_eq!((copy.opacity, copy.z), (256, 999_999_999), "{version}");
            assert_eq!(copy.bitmap.as_ref().unwrap().size(), (4, 1), "{version}");
            bench.cg(&[("ID", "temp")], &[("X", 1)]).unwrap();
            let image = bench.graphics.draw().unwrap();
            let shown = [2, 3].map(|x| image.get_pixel(x, 0).0[..3].to_vec());
            assert_eq!(shown, [[17, 29, 53], [83, 143, 197]], "{version}");
        }
    }

    #[test]
    fn copy_keeps_the_depth_of_an_existing_destination() {
        for version in [247, 290, 481, 500, 555] {
            let mut bench = Bench::new(version);
            bench.put("source", 0, [17, 29, 53, 255]);
            bench.layer("source").z = 1;
            bench.layer("source").opacity = 173;
            bench
                .cg(&[("ID", "target"), ("FILE", "")], &[("Z", 2), ("A", 9)])
                .unwrap();
            let names = [("ID", "source"), ("ID2", "target")];
            bench.run(b"CGACT", &names, &[("COPY", 1)]).unwrap();
            let target = bench.layer("target");
            assert_eq!((target.opacity, target.z), (173, 2), "{version}");
        }
    }

    #[test]
    fn main_canvas_copy2_builds_the_bitmap_saved_as_a_thumbnail() {
        for (version, alias) in [247, 290, 481, 500, 555]
            .into_iter()
            .flat_map(|version| [":/W0/", ":/w0/", ":\\W0\\"].map(|alias| (version, alias)))
        {
            let mut bench = Bench::new(version);
            bench.graphics.size = (2, 1);
            bench.put("background", 0, [17, 29, 53, 255]);
            bench.put("foreground", 0, [83, 143, 197, 255]);
            bench.layer("foreground").position = (1, 0);
            bench.layer("foreground").z = 2;
            bench
                .cg(&[("ID", "temporary"), ("FILE", "")], &[("E", 0)])
                .unwrap();
            bench
                .run(
                    b"CGACT",
                    &[("ID", alias), ("ID2", "temporary")],
                    &[("COPY2", 1)],
                )
                .unwrap();
            bench
                .run(
                    b"CGACT",
                    &[("ID", "temporary")],
                    &[("RECTPAINT2", 1), ("SET", 255)],
                )
                .unwrap();
            let image = bench.graphics.capture_image(b"temporary").unwrap();
            assert_eq!((image.width, image.height), (2, 1), "{version} {alias}");
            assert_eq!(
                image.rgba,
                [17, 29, 53, 255, 83, 143, 197, 255],
                "{version} {alias}"
            );
            assert!(!bench.layer("temporary").visible);
            assert!(bench.graphics.scene.get("", 0).is_none());
        }
    }

    #[test]
    fn main_canvas_copy2_uses_native_window_rgb() {
        let mut bench = Bench::new(555);
        bench.graphics.size = (2, 1);
        let image = |colors: [[u8; 4]; 2], alpha| {
            Some(Bitmap::with_native_alpha(
                yuris_host::Pixels::from_fn(2, 1, |x, _| yuris_host::Pixel(colors[x as usize])),
                alpha,
            ))
        };
        bench.layer("back").bitmap = image([[184, 86, 157, 255], [128, 108, 18, 255]], false);
        bench.layer("veil").bitmap = image([[238, 163, 194, 216], [84, 90, 120, 118]], true);
        bench
            .run(
                b"CGACT",
                &[("ID", ":/W0/"), ("ID2", "snapshot")],
                &[("COPY2", 1)],
            )
            .unwrap();
        bench
            .run(
                b"CGACT",
                &[("ID", "snapshot")],
                &[("RECTPAINT2", 1), ("SET", 255)],
            )
            .unwrap();
        let image = bench.graphics.capture_image(b"snapshot").unwrap();
        // Drapri's Normal row at 0x412d34, then the script's opaque-alpha pass.
        assert_eq!(image.rgba, [229, 151, 188, 255, 108, 99, 64, 255]);
    }

    #[test]
    fn main_canvas_copy2_keeps_worker_state_between_layers() {
        let mut bench = Bench::new(555);
        bench.graphics.size = (2, 1);
        for (name, color, alpha) in [
            ("back", [200, 200, 200, 255], false),
            ("veil", [200, 200, 200, 127], true),
            ("top", [0, 200, 0, 31], true),
        ] {
            bench.layer(name).bitmap = Some(Bitmap::with_native_alpha(
                Pixels::from_fn(2, 1, |_, _| yuris_host::Pixel(color)),
                alpha,
            ));
        }
        bench
            .run(
                b"CGACT",
                &[("ID", ":/W0/"), ("ID2", "snapshot")],
                &[("COPY2", 1)],
            )
            .unwrap();
        bench
            .run(
                b"CGACT",
                &[("ID", "snapshot")],
                &[("RECTPAINT2", 1), ("SET", 255)],
            )
            .unwrap();
        // Drapri's worker 101 followed by two worker 103 jobs. The second
        // marked row consumes the MM3 left by the first (0x41fa30).
        let image = bench.graphics.capture_image(b"snapshot").unwrap();
        assert_eq!(image.rgba, [176, 200, 176, 255, 176, 200, 176, 255]);
    }

    #[test]
    fn main_canvas_copy2_refreshes_the_whole_canvas() {
        let mut bench = Bench::new(555);
        bench.graphics.size = (2, 1);
        let image = |colors: [[u8; 4]; 2], alpha| {
            Some(Bitmap::with_native_alpha(
                Pixels::from_fn(2, 1, |x, _| yuris_host::Pixel(colors[x as usize])),
                alpha,
            ))
        };
        bench.layer("back").bitmap = image([[184, 86, 157, 255], [128, 108, 18, 255]], false);
        bench.layer("veil").bitmap = image([[238, 163, 194, 216], [84, 90, 120, 118]], true);
        let dot = bench.layer("dot");
        dot.bitmap = Some(Bitmap::solid(1, 1, [0, 0, 0, 255]).unwrap());
        dot.position = (1, 0);
        dot.visible = false;
        let snapshot = bench.layer("snapshot");
        snapshot.position = (-5, 0);
        snapshot.visible = false;
        bench.graphics.present("before COPY2").unwrap();
        bench.layer("dot").opacity = 100;
        bench
            .run(
                b"CGACT",
                &[("ID", ":/W0/"), ("ID2", "snapshot")],
                &[("COPY2", 1)],
            )
            .unwrap();
        bench
            .run(
                b"CGACT",
                &[("ID", "snapshot")],
                &[("RECTPAINT2", 1), ("SET", 255)],
            )
            .unwrap();
        let image = bench.graphics.capture_image(b"snapshot").unwrap();
        // An explicit root marks its whole bitmap before the native refresh
        // (0x4261be-0x4261f5), so the second pixel stays in a packed pair.
        let expected = [229, 151, 188, 255, 108, 99, 64, 255];
        assert_eq!(image.rgba, expected);
        assert_eq!(bench.graphics.shown().unwrap().as_raw(), &expected);
        // This fixture keeps the same RGB through the pending full repaint.
        bench.graphics.present("after COPY2").unwrap();
        assert_eq!(bench.graphics.shown().unwrap().as_raw(), &expected);
    }

    #[test]
    fn main_canvas_copy2_keeps_worker_state_between_copies() {
        let mut bench = Bench::new(555);
        bench.graphics.size = (2, 1);
        for (name, color, alpha) in [
            ("back", [200, 200, 200, 255], false),
            ("veil", [200, 200, 200, 127], true),
        ] {
            bench.layer(name).bitmap = Some(Bitmap::with_native_alpha(
                Pixels::from_fn(2, 1, |_, _| yuris_host::Pixel(color)),
                alpha,
            ));
        }
        let snapshot = bench.layer("snapshot");
        snapshot.position = (-5, 0);
        snapshot.visible = false;
        bench
            .run(
                b"CGACT",
                &[("ID", ":/W0/"), ("ID2", "snapshot")],
                &[("COPY2", 1)],
            )
            .unwrap();
        bench.layer("veil").visible = false;
        bench.layer("top").bitmap = Some(Bitmap::with_native_alpha(
            Pixels::from_fn(2, 1, |_, _| yuris_host::Pixel([0, 200, 0, 31])),
            true,
        ));
        bench
            .run(
                b"CGACT",
                &[("ID", ":/W0/"), ("ID2", "snapshot")],
                &[("COPY2", 1)],
            )
            .unwrap();
        bench
            .run(
                b"CGACT",
                &[("ID", "snapshot")],
                &[("RECTPAINT2", 1), ("SET", 255)],
            )
            .unwrap();
        // The unmarked back row leaves the previous copy's MM3 intact.
        let image = bench.graphics.capture_image(b"snapshot").unwrap();
        assert_eq!(image.rgba, [176, 200, 176, 255, 176, 200, 176, 255]);
    }

    #[test]
    fn main_canvas_copy2_keeps_the_pending_window_refresh() {
        let mut bench = Bench::new(555);
        bench.graphics.size = (2, 1);
        for (name, colors, alpha) in [
            ("back", [[189, 96, 185, 255], [178, 105, 10, 255]], false),
            ("veil", [[242, 132, 136, 37], [205, 33, 169, 9]], true),
        ] {
            bench.layer(name).bitmap = Some(Bitmap::with_native_alpha(
                Pixels::from_fn(2, 1, |x, _| yuris_host::Pixel(colors[x as usize])),
                alpha,
            ));
        }
        let snapshot = bench.layer("snapshot");
        snapshot.position = (-5, 0);
        snapshot.visible = false;
        bench
            .run(
                b"CGACT",
                &[("ID", ":/W0/"), ("ID2", "snapshot")],
                &[("COPY2", 1)],
            )
            .unwrap();
        let image = bench.graphics.capture_image(b"snapshot").unwrap();
        assert_eq!(image.rgba, [196, 101, 178, 255, 180, 102, 16, 255]);
        // COPY2 does not clear the native dirty flag. Window painting runs
        // after the tasks and before 0x410d30 clears it (0x404258-0x4043a8).
        // The repeated native rows consume the carry left by the copy.
        bench.graphics.present("after COPY2").unwrap();
        let shown = [197, 101, 178, 255, 180, 102, 16, 255];
        assert_eq!(bench.graphics.shown().unwrap().as_raw(), &shown);
        bench.graphics.present("unchanged next frame").unwrap();
        assert_eq!(bench.graphics.shown().unwrap().as_raw(), &shown);
    }

    #[test]
    fn main_canvas_copy2_does_not_capture_another_window_root() {
        let mut bench = Bench::new(555);
        bench.graphics.size = (1, 1);
        bench.put("back", 0, [17, 29, 53, 255]);
        bench.put("other/back", 0, [83, 143, 197, 255]);
        bench.layer("other/").visible = false;
        bench.run(b"WINDOW", &[("CGID", "other")], &[]).unwrap();
        bench.graphics.present("other root before COPY2").unwrap();
        assert_eq!(
            bench.graphics.shown().unwrap().as_raw(),
            &[83, 143, 197, 255]
        );
        bench.put("other/back", 0, [101, 151, 211, 255]);
        bench
            .run(
                b"CGACT",
                &[("ID", ":/W0/"), ("ID2", "snapshot")],
                &[("COPY2", 1)],
            )
            .unwrap();
        let image = bench.graphics.capture_image(b"snapshot").unwrap();
        assert_eq!(image.rgba, [17, 29, 53, 255]);
        assert_eq!(
            bench.graphics.shown().unwrap().as_raw(),
            &[83, 143, 197, 255]
        );
        bench.graphics.present("other root after COPY2").unwrap();
        assert_eq!(
            bench.graphics.shown().unwrap().as_raw(),
            &[101, 151, 211, 255]
        );
    }

    #[test]
    fn image_export_reads_the_numbered_bitmap_without_drawing_its_effects() {
        use yuris_core::vm::ImageFormat;
        let mut bench = Bench::new(555);
        bench
            .cg(&[("ID", "image"), ("FILE", "")], &[("NO", 2)])
            .unwrap();
        let pixels =
            yuris_host::Pixels::from_raw(2, 1, vec![17, 29, 53, 255, 83, 143, 197, 255]).unwrap();
        let layer = bench
            .graphics
            .scene
            .get_mut("image", 2, false)
            .unwrap()
            .unwrap();
        layer.bitmap = Some(Bitmap::with_native_alpha(pixels, false));
        layer.position = (900, -700);
        layer.clip = (Some(1), Some(1));
        layer.visible = false;
        layer.opacity = 0;
        let mut output = Vec::new();
        bench
            .graphics
            .export_image(b"image.2", &mut output, ImageFormat::Png, 5)
            .unwrap();
        let pixels = yuris_host::decode(&output).unwrap();
        assert_eq!(pixels.dimensions(), (2, 1));
        assert_eq!(pixels.as_raw(), &[17, 29, 53, 255, 83, 143, 197, 255]);
    }

    #[test]
    fn main_canvas_copy2_clips_the_source_and_keeps_other_names_missing() {
        let mut bench = Bench::new(555);
        bench.graphics.size = (2, 1);
        bench.put("background", 0, [17, 29, 53, 255]);
        bench.put("foreground", 0, [83, 143, 197, 255]);
        bench.layer("foreground").position = (1, 0);
        bench.layer("foreground").z = 2;
        bench
            .run(
                b"CGACT",
                &[("ID", ":/W0/"), ("ID2", "cropped")],
                &[("COPY2", 1), ("X", 1), ("X2", 999)],
            )
            .unwrap();
        let image = bench.graphics.capture_image(b"cropped").unwrap();
        assert_eq!((image.width, image.height), (1, 1));
        assert_eq!(image.rgba, [83, 143, 197, 255]);
        for name in ["", "missing", ":/W1/", ":/W0/.0"] {
            bench
                .run(
                    b"CGACT",
                    &[("ID", name), ("ID2", "untouched")],
                    &[("COPY2", 1)],
                )
                .unwrap();
            assert!(bench.graphics.scene.get("untouched", 0).is_none(), "{name}");
        }
    }

    #[test]
    fn image_snapshot_ignores_storage_retained_after_a_shrink() {
        for version in [481, 555] {
            let mut bench = Bench::new(version);
            let pixels = Pixels::from_raw(1, 1, (0..24u8).collect()).unwrap();
            assert_eq!(pixels.as_raw().len(), 24);
            bench.layer("source").bitmap = Some(Bitmap::with_native_alpha(pixels, false));
            let image = bench.graphics.capture_image(b"source").unwrap();
            assert_eq!((image.width, image.height), (1, 1));
            assert_eq!(image.rgba, [0, 1, 2, 3]);
        }
    }

    #[test]
    fn image_restoration_checks_scene_storage_and_keeps_the_old_node_on_failure() {
        let mut bench = Bench::new(555);
        for index in 0..12 {
            let length = 64 * 1024 * 1024 - if index == 11 { 8 } else { 0 };
            let pixels = Pixels::from_raw(1, 1, vec![0; length]).unwrap();
            bench.layer(&format!("keep{index}")).bitmap =
                Some(Bitmap::with_native_alpha(pixels, false));
        }
        let old = Pixels::from_raw(1, 1, vec![5, 7, 11, 13]).unwrap();
        let layer = bench.layer("dest");
        layer.bitmap = Some(Bitmap::with_native_alpha(old, true));
        layer.position = (23, -17);
        layer.z = 41;
        assert_eq!(bench.graphics.scene.bitmap_bytes(), SCENE_BYTES - 4);
        let mut image = SavedImage::new(3, 1).unwrap();
        image.rgba.fill(19);
        assert!(bench.graphics.restore_image(b"dest", image).is_err());
        assert_eq!(bench.graphics.scene.bitmap_bytes(), SCENE_BYTES - 4);
        let layer = bench.graphics.scene.get("dest", 0).unwrap();
        assert_eq!((layer.position, layer.z), ((23, -17), 41));
        let Bitmap::Image { pixels, .. } = layer.bitmap.as_ref().unwrap() else {
            panic!("old bitmap changed kind")
        };
        assert_eq!(pixels.as_raw(), &[5, 7, 11, 13]);
        assert!(layer.bitmap.as_ref().unwrap().has_alpha());
        // Replacement may reclaim the old buffer. Its aliases still count.
        let alias = layer.bitmap.clone();
        bench.layer("alias").bitmap = alias;
        assert!(
            bench
                .graphics
                .restore_image(b"dest", SavedImage::new(2, 1).unwrap())
                .is_err()
        );
        bench.graphics.scene.remove("alias", Some(0));
        let mut image = SavedImage::new(2, 1).unwrap();
        image.rgba.fill(29);
        bench.graphics.restore_image(b"dest", image).unwrap();
        assert_eq!(bench.graphics.scene.bitmap_bytes(), SCENE_BYTES);
    }

    #[test]
    fn a_real_file_normalizes_zero_alpha_rgb_only_on_modern_engines() {
        let directory =
            std::env::temp_dir().join(format!("yuris-cg-decoded-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("sample.png");
        let transparent = [19, 97, 223, 0];
        let visible = [173, 23, 61, 111];
        let mut image = yuris_host::surface(2, 1, transparent).unwrap();
        image.get_pixel_mut(1, 0).0 = visible;
        yuris_host::save_png(&path, &image).unwrap();

        let rows = VERSIONS.map(|version| {
            let mut bench = Bench::new(version);
            bench.assets = Assets::new(&directory).unwrap();
            bench
                .cg(&[("ID", "a"), ("FILE", "sample.png")], &[])
                .unwrap();
            bench.row("a", 0)
        });
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();

        for (version, row) in VERSIONS.into_iter().zip(rows) {
            let first = if version == 247 {
                transparent
            } else {
                [128, 128, 128, 0]
            };
            assert_eq!(row, [first, visible], "{version}");
        }
    }

    #[test]
    fn a_file_applies_mid_to_the_source_before_padding() {
        let mut bench = Bench::new(481);
        let mut source = yuris_host::surface(2, 1, [17, 29, 53, 111]).unwrap();
        source.get_pixel_mut(1, 0).0 = [83, 143, 197, 113];
        bench
            .graphics
            .cache
            .insert(b"a.png".to_vec(), source.into());
        let mut mask = yuris_host::surface(2, 1, [213, 179, 19, 97]).unwrap();
        mask.get_pixel_mut(1, 0).0 = [71, 31, 203, 67];
        bench.layer("mask").bitmap = Some(mask.into());
        bench
            .cg(
                &[("ID", "a"), ("FILE", "a.png"), ("MID", "mask")],
                &[("SX", 3), ("SY", 2)],
            )
            .unwrap();
        let bitmap = bench.layer("a").bitmap.as_ref().unwrap();
        assert_eq!(bitmap.size(), (3, 2));
        assert_eq!(texel(bitmap, 0, 0), [17, 29, 53, 19]);
        assert_eq!(texel(bitmap, 1, 0), [83, 143, 197, 203]);
        assert_eq!(texel(bitmap, 2, 0), [0, 0, 0, 255]);
        assert_eq!(texel(bitmap, 0, 1), [0, 0, 0, 255]);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn cg_same_integer_x_keeps_its_fractional_position() {
        let mut bench = Bench::new(555);
        bench.put("a", 0, [9, 19, 29, 255]);
        let id = [("ID", "a")];
        bench.cg(&id, &[("X", 7)]).unwrap();
        assert_eq!(bench.layer("a").transform.position.0, 700);
        bench.cg(&id, &[("FX", 729)]).unwrap();
        assert_eq!(bench.layer("a").position.0, 7);
        bench.cg(&id, &[("X", 7)]).unwrap();
        assert_eq!(bench.layer("a").transform.position.0, 729);
        bench.cg(&id, &[("X", -3)]).unwrap();
        assert_eq!(bench.layer("a").transform.position.0, -300);
    }

    #[test]
    fn cg_stores_the_remalloc_switch_and_native_texture_fields() {
        for (version, x_scale, y_scale) in [
            (481, "FBX", "FBY"),
            (500, "FSX", "FSY"),
            (555, "FBX", "FBY"),
        ] {
            let mut bench = Bench::new(version);
            bench.put("a", 0, [9, 19, 29, 255]);
            let id = [("ID", "a")];
            bench
                .cg(
                    &id,
                    &[
                        (x_scale, 13_007),
                        (y_scale, -9_113),
                        ("REMALLOC", 2),
                        ("FSD", -8),
                        ("FMD", 0x123_4567),
                        ("FQU", 0x197),
                    ],
                )
                .unwrap();
            let layer = bench.layer("a");
            assert_eq!(layer.transform.scale, (13_007, -9_113), "{version}");
            assert!(layer.remalloc, "{version}");
            assert_eq!(layer.texture_saturation, 0, "{version}");
            assert_eq!(layer.texture_modulation, 0x100_0000, "{version}");
            assert_eq!(layer.texture_quality, -105, "{version}");

            bench
                .cg(&id, &[("REMALLOC", -7), ("FSD", 384), ("FMD", -11)])
                .unwrap();
            let layer = bench.layer("a");
            assert!(!layer.remalloc, "{version}");
            assert_eq!(layer.texture_saturation, 256, "{version}");
            assert_eq!(layer.texture_modulation, 0, "{version}");
            assert_eq!(layer.texture_quality, -105, "{version}");
            assert!(bench.stubs().is_empty());
        }
    }

    #[test]
    fn a_texture_upload_sets_the_pivot_from_odd_bitmap_dimensions() {
        let mut bench = Bench::new(555);
        bench.graphics.texture_backend = true;
        let layer = bench.layer("a");
        layer.bitmap = Some(Bitmap::solid(9, 5, [41, 79, 113, 255]).unwrap());
        layer.transform.center = (473, -293);
        bench.cg(&[("ID", "a")], &[("TEX", 1)]).unwrap();
        let layer = bench.layer("a");
        assert_eq!(layer.texture.as_ref().unwrap().bitmap().size(), (9, 5));
        assert_eq!(layer.transform.center, (4, 2));
    }

    #[test]
    fn cg_mode_keeps_the_low_byte() {
        let mut bench = Bench::new(555);
        bench.put("a", 0, [9, 19, 29, 255]);
        let id = [("ID", "a")];
        bench.cg(&id, &[("MODE", 257)]).unwrap();
        assert_eq!(bench.layer("a").blend, Blend::Add);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn texture_capture_needs_both_canvas_dimensions() {
        let mut bench = Bench::new(555);
        bench.graphics.texture_backend = true;
        bench.put("source", 0, [41, 97, 211, 255]);
        bench.cg(&[("ID", "source")], &[("TEX", 1)]).unwrap();
        let old = [217, 93, 17, 255];
        for size in [(64, 47), (63, 48)] {
            bench.layer("capture").bitmap = Some(Bitmap::solid(size.0, size.1, old).unwrap());
            bench
                .cg(&[("ID", "capture")], &[("DXBUF", 1), ("E", 0)])
                .unwrap();
            bench.cg(&[("ID", "source")], &[("DXDRAW", 0)]).unwrap();
            let capture = bench.layer("capture").bitmap.as_ref().unwrap();
            assert_eq!(capture.size(), size);
            assert_eq!(texel(capture, 0, 0), old);
        }
    }

    #[test]
    fn size2_without_a_worker_keeps_the_named_destination_bytes() {
        for version in [247, 290, 481, 500, 555] {
            for mode in [0, -1, 2] {
                if version == 247 && mode == 2 {
                    continue;
                }
                let mut bench = Bench::new(version);
                bench.layer("src").bitmap = Some(Bitmap::solid(5, 3, [29, 145, 11, 255]).unwrap());
                let retained = [109, 51, 173, 255];
                bench.layer("dest").bitmap = Some(Bitmap::solid(3, 1, retained).unwrap());
                bench
                    .run(
                        b"CGACT",
                        &[("ID", "src"), ("ID2", "dest")],
                        &[("SIZE2", mode), ("SX", 3), ("SY", 1)],
                    )
                    .unwrap();
                let bitmap = bench.layer("dest").bitmap.as_ref().unwrap();
                assert_eq!(bitmap.size(), (3, 1));
                for x in 0..3 {
                    assert_eq!(texel(bitmap, x, 0), retained, "{version} {mode}");
                }
                assert!(bench.stubs().is_empty());
                bench
                    .run(
                        b"CGACT",
                        &[("ID", "src")],
                        &[("SIZE2", mode), ("SX", 3), ("SY", 1)],
                    )
                    .unwrap();
                assert_eq!(bench.layer("src").bitmap.as_ref().unwrap().size(), (3, 1));
            }
        }
    }

    #[test]
    fn c2_size_uses_fixed_operands_and_integer_nearest_steps() {
        let mut bench = Bench::new(481);
        let source = Pixels::from_fn(7, 5, |x, y| {
            yuris_host::Pixel([
                (3 + 13 * x + 7 * y) as u8,
                (171 - 9 * x - 11 * y) as u8,
                (31 + 5 * x + 17 * y) as u8,
                (91 + 3 * x + 19 * y) as u8,
            ])
        });
        bench.layer("src").bitmap = Some(source.into());
        bench
            .run(
                b"CGACT",
                &[("ID", "src")],
                &[
                    ("SIZE", 1),
                    ("FX", 175),
                    ("FX2", 459),
                    ("FSX", 351),
                    ("FY", 200),
                    ("FY2", 339),
                    ("FSY", 299),
                    ("SX", 7),
                    ("SY", 5),
                ],
            )
            .unwrap();
        let image = bench
            .layer("src")
            .bitmap
            .as_mut()
            .unwrap()
            .pixels_mut()
            .unwrap();
        assert_eq!(image.dimensions(), (3, 2));
        assert_eq!(image.get_pixel(0, 0).0, [30, 140, 70, 132]);
        assert_eq!(image.get_pixel(2, 1).0, [63, 111, 97, 157]);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn c2_size2_500_scales_the_fractional_start_with_the_span() {
        let mut bench = Bench::new(500);
        let source = Pixels::from_fn(4, 3, |x, y| {
            yuris_host::Pixel(if (x, y) == (0, 0) {
                [13, 71, 200, 91]
            } else {
                [101, 47, 39, 255]
            })
        });
        bench.layer("src").bitmap = Some(source.into());
        bench
            .run(
                b"CGACT",
                &[("ID", "src")],
                &[
                    ("SIZE2", 1),
                    ("FX", 25),
                    ("FX2", 225),
                    ("FSX", 500),
                    ("FSY", 300),
                ],
            )
            .unwrap();
        let image = bench
            .layer("src")
            .bitmap
            .as_mut()
            .unwrap()
            .pixels_mut()
            .unwrap();
        assert_eq!(image.dimensions(), (5, 3));
        // 200 * 64 / 400 = 32, sharpened to 8. The first row has Y weight 0.
        assert_eq!(image.get_pixel(0, 0).0, [15, 70, 194, 96]);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn four_leaf_option_two_selects_its_two_resize_workers() {
        for (op, x, expected) in [("SIZE2", 1, 80), ("SIZE3", 0, 14)] {
            let mut bench = Bench::new(247);
            let reds = [
                2, 8, 10, 20, 21, 32, 45, 68, 50, 60, 100, 160, 84, 96, 110, 170,
            ];
            bench.layer("s").bitmap = Some(
                Pixels::from_fn(4, 4, |x, y| {
                    yuris_host::Pixel([reds[(4 * y + x) as usize], 3, 20, 255])
                })
                .into(),
            );
            bench
                .run(b"CGACT", &[("ID", "s")], &[(op, 2), ("SX", 2), ("SY", 2)])
                .unwrap();
            let bitmap = bench.layer("s").bitmap.as_ref().unwrap();
            assert_eq!(bitmap.size(), (2, 2));
            assert_eq!(texel(bitmap, x, 0), [expected, 3, 20, 255]);
            assert!(bench.stubs().is_empty());
        }
    }

    #[test]
    fn four_leaf_named_resize_keeps_the_existing_dib_alpha_allocation() {
        for (source_alpha, target_alpha, named, expected_alpha) in [
            (true, false, true, false),
            (true, true, true, true),
            (false, true, true, false),
            (true, false, false, true),
        ] {
            let mut bench = Bench::new(247);
            let mut source = yuris_host::surface(3, 2, [31, 101, 93, 255]).unwrap();
            if source_alpha {
                for pixel in source.pixels_mut() {
                    pixel[3] = 137;
                }
            }
            bench.layer("src").bitmap = Some(Bitmap::with_native_alpha(source, source_alpha));
            bench.layer("dst").bitmap = Some(
                Bitmap::solid(3, 2, [97, 67, 83, if target_alpha { 67 } else { 255 }]).unwrap(),
            );
            let layers: &[(&str, &str)] = if named {
                &[("ID", "src"), ("ID2", "dst")]
            } else {
                &[("ID", "src")]
            };
            bench
                .run(b"CGACT", layers, &[("SIZE", 1), ("SX", 3), ("SY", 2)])
                .unwrap();
            let bitmap = bench
                .layer(if named { "dst" } else { "src" })
                .bitmap
                .as_ref()
                .unwrap();
            assert_eq!(bitmap.has_alpha(), expected_alpha);
            assert_eq!(
                texel(bitmap, 1, 1),
                [31, 101, 93, if expected_alpha { 137 } else { 255 }]
            );
        }
    }

    #[test]
    fn a_resize_without_id2_never_reuses_the_input_buffers_capacity() {
        for version in [481, 500, 555] {
            let mut bench = Bench::new(version);
            bench.layer("picture").bitmap = Some(
                yuris_host::surface(7, 5, [57, 97, 131, 255])
                    .unwrap()
                    .into(),
            );
            bench.cg(&[("ID", "picture")], &[("REMALLOC", 1)]).unwrap();
            bench
                .run(
                    b"CGACT",
                    &[("ID", "picture")],
                    &[("SIZE", 1), ("SX", 3), ("SY", 2)],
                )
                .unwrap();
            let pixels = bench
                .layer("picture")
                .bitmap
                .as_mut()
                .unwrap()
                .pixels_mut()
                .unwrap();
            assert_eq!(pixels.dimensions(), (3, 2));
            assert_eq!(pixels.as_raw().len(), 24, "{version}");
        }
    }

    #[test]
    fn rotation2_has_a_555_worker_and_is_ignored_by_481() {
        for (version, expected) in [(481, [203, 43, 113, 255]), (555, [21, 53, 91, 255])] {
            let mut bench = Bench::new(version);
            bench.put("a", 0, [21, 53, 91, 255]);
            bench.put("b", 0, [203, 43, 113, 255]);
            bench
                .run(
                    b"CGACT",
                    &[("ID", "a"), ("ID2", "b")],
                    &[("ROTATION2", 1), ("SET", 0)],
                )
                .unwrap();
            assert_eq!(bench.row("b", 0), [expected; 2]);
            assert!(bench.stubs().is_empty(), "{version}");
        }
    }

    #[test]
    fn a_247_resize_moves_each_endpoint_into_the_bitmap() {
        let resize = |version, op, x2, y2| {
            let mut bench = Bench::new(version);
            let source = Pixels::from_fn(5, 3, |x, y| {
                yuris_host::Pixel([10 + x as u8, 20 + y as u8, 30, 255])
            });
            bench.layer("src").bitmap = Some(source.into());
            bench
                .run(
                    b"CGACT",
                    &[("ID", "src")],
                    &[
                        (op, 1),
                        ("SX", 5),
                        ("SY", 3),
                        ("X", -2),
                        ("Y", -1),
                        ("X2", x2),
                        ("Y2", y2),
                    ],
                )
                .unwrap();
            let bitmap = bench.layer("src").bitmap.as_mut().unwrap();
            bitmap.pixels_mut().unwrap().clone().into_raw()
        };
        // Four-leaf's camera asks for X2=800 and Y2=600 of an 800x600 layer.
        for (x2, y2) in [(5, 3), (9, 7)] {
            for op in ["SIZE", "SIZE2", "SIZE3"] {
                assert_eq!(resize(247, op, x2, y2), resize(247, op, 4, 2), "{op}");
            }
        }
        let whole = resize(247, "SIZE", 5, 3);
        assert_eq!(whole[..4], [10, 20, 30, 255]);
        assert_eq!(whole[whole.len() - 4..], [14, 22, 30, 255]);
        assert_ne!(resize(290, "SIZE", 5, 3), whole);
    }

    #[test]
    fn c2_legacy_size_and_size2_count_rows_from_the_bottom() {
        let legacy = match ResizePass::for_host() {
            ResizePass::Worker => 44,
            ResizePass::Scalar => 45,
        };
        for version in [247, 290] {
            for (op, expected) in [
                ("SIZE", 48),
                ("SIZE2", if version == 247 { 51 } else { legacy }),
            ] {
                let mut bench = Bench::new(version);
                let source = Pixels::from_fn(5, 3, |x, y| {
                    yuris_host::Pixel([(17 + 11 * x + 20 * y) as u8, 51, 81, 255])
                });
                bench.layer("src").bitmap = Some(source.into());
                bench
                    .run(b"CGACT", &[("ID", "src")], &[(op, 1), ("SX", 3), ("SY", 2)])
                    .unwrap();
                let pixels = bench
                    .layer("src")
                    .bitmap
                    .as_mut()
                    .unwrap()
                    .pixels_mut()
                    .unwrap();
                assert_eq!(pixels.dimensions(), (3, 2));
                assert_eq!(pixels.get_pixel(0, 1).0, [57, 51, 81, 255]);
                assert_eq!(pixels.get_pixel(1, 0)[0], expected, "{version} {op}");
            }
        }
    }

    #[test]
    fn swap_leaves_z_and_position_on_their_ids() {
        for version in [247, 290, 481, 500, 555] {
            let mut bench = Bench::new(version);
            bench.put("a", 0, [1, 0, 0, 255]);
            bench.put("b", 0, [2, 0, 0, 255]);
            let layer = bench.layer("a");
            (layer.z, layer.position, layer.opacity) = (10, (1, 2), 100);
            let layer = bench.layer("b");
            (layer.z, layer.position, layer.opacity) = (20, (5, 6), 200);
            bench
                .run(b"CGACT", &[("ID", "a"), ("ID2", "b")], &[("SWAP", 1)])
                .unwrap();
            let layer = bench.layer("a");
            assert_eq!(
                (layer.z, layer.position, layer.opacity),
                (10, (1, 2), 200),
                "{version}"
            );
            assert_eq!(bench.row("a", 0)[0], [2, 0, 0, 255]);
            let layer = bench.layer("b");
            assert_eq!((layer.z, layer.position, layer.opacity), (20, (5, 6), 100));
            bench
                .run(b"CGACT", &[("ID", "a"), ("ID2", "b")], &[("SWAP2", 1)])
                .unwrap();
            assert_eq!(bench.layer("a").opacity, 200);
            assert_eq!(bench.row("a", 0)[0], [1, 0, 0, 255]);
        }
    }

    #[test]
    fn swap2_moves_texture_clip_and_user_fields_with_the_bitmap() {
        for version in VERSIONS {
            let mut bench = Bench::new(version);
            for (name, n) in [("a", 1), ("b", 3)] {
                bench.put(name, 0, [n, 37, 89, 255]);
                let layer = bench.layer(name);
                let n = i64::from(n);
                layer.z = n;
                layer.position = (n + 17, -n);
                layer.clip = (Some(n * 5), Some(n * 3));
                layer.opacity = (n * 53) as u16;
                layer.visible = n == 1;
                layer.blend = if n == 1 { Blend::Add } else { Blend::Multiply };
                layer.transition.mask = Some((format!("mask{n}"), n));
                layer.transition.progress = (n * 23) as u16;
                layer.transition.precision = n as i16 * 47;
                layer.transform.position = (n * 211, -n * 79);
                layer.remalloc = n == 3;
                layer.user_integers = [n + 9, -n - 21];
                layer.texture = Some(Texture::upload(layer.bitmap.as_ref().unwrap()));
            }
            bench
                .run(b"CGACT", &[("ID", "a"), ("ID2", "b")], &[("SWAP2", 1)])
                .unwrap();
            let a = bench.layer("a");
            assert_eq!(a.position, (18, -1), "{version}");
            assert_eq!(a.z, if version == 247 { 3 } else { 1 }, "{version}");
            assert_eq!(a.clip, (Some(15), Some(9)), "{version}");
            assert_eq!(
                (a.opacity, a.visible, a.blend),
                (53, true, Blend::Add),
                "{version}"
            );
            assert_eq!(
                (a.transition.progress, a.transition.precision),
                (23, 47),
                "{version}"
            );
            assert_eq!(a.transition.mask, Some(("mask3".into(), 3)), "{version}");
            assert_eq!(a.transform.position, (633, -237), "{version}");
            assert_eq!(a.user_integers, [12, -24], "{version}");
            assert!(a.remalloc, "{version}");
            assert_eq!(
                texel(a.texture.as_ref().unwrap().bitmap(), 0, 0),
                [3, 37, 89, 255]
            );
        }
    }

    #[test]
    fn a_247_swap2_changes_query_z_without_moving_the_nodes_again() {
        let mut bench = Bench::new(247);
        for (name, z, color) in [("a", 1, 79), ("b", 5, 193)] {
            bench.put(name, 0, [color, 0, 0, 255]);
            bench.layer(name).z = z;
        }
        bench
            .run(b"CGACT", &[("ID", "a"), ("ID2", "b")], &[("SWAP2", 1)])
            .unwrap();
        assert_eq!((bench.layer("a").z, bench.layer("b").z), (5, 1));
        // The original a bitmap now draws at b, still above a.
        assert_eq!(bench.graphics.draw().unwrap().get_pixel(0, 0)[0], 79);
        // The native insertion scans raw Z in current list order. It
        // encounters a's Z=5 before b's Z=1, and inserts Z=3 before a.
        bench.put("between", 0, [241, 0, 0, 255]);
        bench.cg(&[("ID", "between")], &[("Z", 3)]).unwrap();
        bench.cg(&[("ID", "b")], &[("E", 0)]).unwrap();
        assert_eq!(bench.graphics.draw().unwrap().get_pixel(0, 0)[0], 193);
    }

    #[test]
    fn swap_with_a_missing_layer_creates_it() {
        for op in ["SWAP", "SWAP2"] {
            let mut bench = Bench::new(481);
            bench.put("a", 0, [1, 0, 0, 255]);
            bench.layer("a").opacity = 100;
            bench
                .run(b"CGACT", &[("ID", "a"), ("ID2", "b")], &[(op, 1)])
                .unwrap();
            assert!(bench.layer("a").bitmap.is_none());
            assert_eq!(bench.row("b", 0)[0], [1, 0, 0, 255]);
            let opacity = if op == "SWAP" { 100 } else { 256 };
            assert_eq!(bench.layer("b").opacity, opacity);
        }
    }

    #[test]
    fn swap_inserts_both_layers_again_among_their_equals() {
        // 247 skips the insertion when both have the same Z.
        for (version, z, expected) in [
            (247, 0, [1, 2, 3]),
            (247, 1, [1, 2, 3]),
            (290, 0, [1, 3, 2]),
            (481, 0, [2, 3, 1]),
            (500, 1, [2, 1, 3]),
            (555, 0, [2, 3, 1]),
        ] {
            let mut bench = Bench::new(version);
            for name in ["a", "c", "b"] {
                bench.put(name, 0, [0, 0, 0, 255]);
            }
            // The numbers are 1 for a, 2 for c and 3 for b, bottom first.
            if z != 0 {
                for (name, z) in [("a", 0), ("c", 0), ("b", z)] {
                    bench.layer(name).z = z;
                }
            }
            bench
                .run(b"CGACT", &[("ID", "a"), ("ID2", "b")], &[("SWAP", 1)])
                .unwrap();
            for (name, color) in [("a", 1), ("c", 2), ("b", 3)] {
                bench.put(name, 0, [color, 0, 0, 255]);
            }
            let mut top_down = Vec::new();
            for _ in 0..3 {
                let top = bench.graphics.draw().unwrap().get_pixel(0, 0)[0];
                top_down.push(top);
                bench.layer(["a", "c", "b"][usize::from(top) - 1]).visible = false;
            }
            top_down.reverse();
            assert_eq!(top_down, expected, "{version}");
        }
    }

    #[test]
    fn swap_of_a_layer_with_itself_inserts_it_again() {
        // Drapri `0x42c084` takes both nodes out and inserts them, also when
        // they are one node. Four-leaf `0x418fb6` returns on equal Z. A new
        // equal goes to the bottom in 247 and 290. Two layers overlap, and
        // the first one is swapped with itself.
        for (version, top) in [(247, 1), (290, 2), (481, 1), (500, 1), (555, 1)] {
            for op in ["SWAP", "SWAP2"] {
                let mut bench = Bench::new(version);
                bench.put("a", 0, [1, 0, 0, 255]);
                bench.put("b", 0, [2, 0, 0, 255]);
                let before = bench.graphics.draw().unwrap().get_pixel(0, 0)[0];
                bench
                    .run(b"CGACT", &[("ID", "a"), ("ID2", "a")], &[(op, 1)])
                    .unwrap();
                let after = bench.graphics.draw().unwrap().get_pixel(0, 0)[0];
                assert_eq!(after, top, "{version} {op}, was {before}");
            }
        }
    }

    #[test]
    fn swap_without_a_second_layer_is_reported() {
        // Drapri `0x428d63` and Erewhon `0x42ea6e` report a missing ID2.
        for op in ["SWAP", "SWAP2"] {
            let mut bench = Bench::new(481);
            bench.put("a", 0, [1, 0, 0, 255]);
            bench.put("b", 0, [2, 0, 0, 255]);
            let error = bench.run(b"CGACT", &[("ID", "a")], &[(op, 1)]).unwrap_err();
            assert_eq!(error.to_string(), "CGACT COPY and SWAP require ID2");
            assert_eq!(bench.graphics.draw().unwrap().get_pixel(0, 0)[0], 2);
        }
    }

    #[test]
    fn a_247_swap_of_unequal_z_inserts_both_again() {
        // A new equal goes to the bottom, so b stays below c. It would be on
        // top with the older place of a.
        let mut bench = Bench::new(247);
        for (name, z, color) in [("a", 0, 1), ("c", 1, 2), ("b", 1, 3)] {
            bench.put(name, 0, [color, 0, 0, 255]);
            bench.layer(name).z = z;
        }
        bench
            .run(b"CGACT", &[("ID", "a"), ("ID2", "b")], &[("SWAP", 1)])
            .unwrap();
        assert_eq!(bench.graphics.draw().unwrap().get_pixel(0, 0)[0], 2);
    }

    #[test]
    fn four_leaf_rectpaint_crops_and_fills_the_inverse_alpha_plane() {
        for marked in [false, true] {
            for named in [false, true] {
                let mut bench = Bench::new(247);
                bench.layer("src").bitmap = Some(Bitmap::with_native_alpha(
                    yuris_host::surface(3, 2, [9, 8, 7, 40]).unwrap(),
                    marked,
                ));
                let names = if named {
                    vec![("ID", "src"), ("ID2", "dst")]
                } else {
                    vec![("ID", "src")]
                };
                bench
                    .run(
                        b"CGACT",
                        &names,
                        &[
                            ("RECTPAINT", 1),
                            ("SET", 0x8012_3456),
                            ("X", 1),
                            ("Y", 1),
                            ("X2", 2),
                            ("Y2", 1),
                        ],
                    )
                    .unwrap();
                let id = if named { "dst" } else { "src" };
                let mut bitmap = bench.layer(id).bitmap.clone().unwrap();
                assert_eq!(bitmap.size(), (2, 1));
                assert_eq!(bitmap.has_alpha(), marked);
                for x in 0..2 {
                    assert_eq!(
                        bitmap.pixels_mut().unwrap().get_pixel(x, 0).0,
                        [0x12, 0x34, 0x56, if marked { 127 } else { 255 }],
                    );
                }
                if named {
                    assert_eq!(bench.layer("src").bitmap.as_ref().unwrap().size(), (3, 2));
                }
            }
        }
    }

    #[test]
    fn four_leaf_rectpaint_rejects_a_negative_extent_and_fills_the_whole_layer() {
        for marked in [false, true] {
            let mut bench = Bench::new(247);
            let old = yuris_host::surface(4, 4, [9, 8, 7, 40]).unwrap();
            bench.layer("src").bitmap = Some(Bitmap::with_native_alpha(old, marked));
            for (start, end) in [("X", "X2"), ("Y", "Y2")] {
                for last in [0, 1] {
                    let values = [("RECTPAINT", 1), (start, 3), (end, last)];
                    let result = bench.run(b"CGACT", &[("ID", "src")], &values);
                    assert!(result.is_err(), "{start} {last}");
                    assert_eq!(bench.layer("src").bitmap.as_ref().unwrap().size(), (4, 4));
                }
            }
            for (set, alpha) in [(0xff12_3456_u32, 0), (0x0012_3456, 255)] {
                let values = [("RECTPAINT", 1), ("SET", i64::from(set))];
                bench.run(b"CGACT", &[("ID", "src")], &values).unwrap();
                let layer = bench.layer("src").bitmap.clone().unwrap();
                assert_eq!(layer.size(), (4, 4));
                assert_eq!(layer.has_alpha(), marked);
                let alpha = if marked { alpha } else { 255 };
                assert_eq!(texel(&layer, 3, 3), [0x12, 0x34, 0x56, alpha]);
            }
            for (start, end, size) in [("X", "X2", (0, 4)), ("Y", "Y2", (4, 0))] {
                let old = yuris_host::surface(4, 4, [9, 8, 7, 40]).unwrap();
                bench.layer("src").bitmap = Some(Bitmap::with_native_alpha(old, marked));
                let values = [("RECTPAINT", 1), (start, 1), (end, 0)];
                bench.run(b"CGACT", &[("ID", "src")], &values).unwrap();
                assert_eq!(bench.layer("src").bitmap.as_ref().unwrap().size(), size);
            }
        }
    }

    #[test]
    fn rectpaint_stores_alpha_and_the_flag_by_version() {
        // A 2x1 layer. The area is the left pixel, or the whole layer.
        let paint = |version, op: &str, set, whole: bool, alpha: bool, solid: bool| {
            let mut bench = Bench::new(version);
            let color = [9, 8, 7, if alpha { 40 } else { 255 }];
            bench.layer("a").bitmap = Some(if solid {
                Bitmap::solid(2, 1, color).unwrap()
            } else {
                yuris_host::surface(2, 1, color).unwrap().into()
            });
            let mut numbers = vec![(op, 1), ("SET", set)];
            if !whole {
                numbers.push(("X2", 0));
            }
            bench.run(b"CGACT", &[("ID", "a")], &numbers).unwrap();
            let bitmap = bench.layer("a").bitmap.clone().unwrap();
            (bitmap.has_alpha(), bench.row("a", 0))
        };
        const OLD: [u8; 4] = [9, 8, 7, 40];
        const OPAQUE: [u8; 4] = [9, 8, 7, 255];
        for solid in [false, true] {
            for version in [290, 481, 500, 555] {
                let paint = |op, set, whole, alpha| paint(version, op, set, whole, alpha, solid);
                // RECTPAINT writes an opaque pixel and keeps the flag.
                let red = [0x12, 0x34, 0x56, 255];
                let color = 0x0012_3456;
                assert_eq!(paint("RECTPAINT", color, false, true), (true, [red, OLD]));
                assert_eq!(paint("RECTPAINT", color, true, true), (true, [red, red]));
                assert_eq!(paint("RECTPAINT", color, true, false), (false, [red, red]));
                // Only a whole repaint at 255 clears the flag.
                let alpha = |a| [9, 8, 7, a];
                assert_eq!(
                    paint("RECTPAINT2", 255, true, true),
                    (false, [OPAQUE, OPAQUE])
                );
                assert_eq!(paint("RECTPAINT2", 255, false, true), (true, [OPAQUE, OLD]));
                assert_eq!(
                    paint("RECTPAINT2", 255, false, false),
                    (true, [OPAQUE, OPAQUE])
                );
                assert_eq!(
                    paint("RECTPAINT2", 254, true, false),
                    (true, [alpha(254), alpha(254)])
                );
                let full = 0xff12_3456;
                assert_eq!(paint("RECTPAINT3", full, true, true), (false, [red, red]));
                assert_eq!(
                    paint("RECTPAINT3", full, false, false),
                    (true, [red, OPAQUE])
                );
                let half = [0x12, 0x34, 0x56, 0x80];
                assert_eq!(
                    paint("RECTPAINT3", 0x8012_3456, true, false),
                    (true, [half, half])
                );
            }
        }
    }

    #[test]
    fn four_leaf_named_resize_allocates_the_alpha_plane_only_with_new_rgb() {
        let mut bench = Bench::new(247);
        let source = [37, 73, 131, 184];
        bench.put("src", 0, source);
        bench.put("dst", 0, [11, 17, 29, 255]);
        let resize = |bench: &mut Bench, width| {
            bench
                .run(
                    b"CGACT",
                    &[("ID", "src"), ("ID2", "dst")],
                    &[("SIZE", 1), ("SX", width), ("SY", 1)],
                )
                .unwrap();
        };
        resize(&mut bench, 2);
        let target = bench.layer("dst").bitmap.as_ref().unwrap();
        assert!(!target.has_alpha());
        assert_eq!(texel(target, 1, 0), [37, 73, 131, 255]);
        resize(&mut bench, 3);
        let target = bench.layer("dst").bitmap.as_ref().unwrap();
        assert!(target.has_alpha());
        assert_eq!(texel(target, 2, 0), source);
        bench.put("src", 0, [83, 37, 191, 255]);
        resize(&mut bench, 3);
        let target = bench.layer("dst").bitmap.as_ref().unwrap();
        assert!(!target.has_alpha());
        assert_eq!(texel(target, 2, 0), [83, 37, 191, 255]);
    }

    #[test]
    fn a_resize_into_a_kept_buffer_leaves_the_target_flag() {
        // 290, 481 and 500 copy the flag only with a new buffer: not into a
        // target of the same size, nor into one REMALLOC lets them keep.
        for (version, remalloc, size, expected) in [
            (290, false, 2, false),
            (481, false, 2, false),
            (500, false, 2, false),
            (555, false, 2, true),
            (290, false, 3, true),
            (481, false, 1, true),
            (481, true, 1, false),
            (500, true, 1, false),
            (555, true, 1, true),
        ] {
            for alpha in [false, true] {
                let mut bench = Bench::new(version);
                let image = |flag| {
                    let pixels = yuris_host::surface(2, 2, [1, 2, 3, 0]).unwrap();
                    Some(Bitmap::with_native_alpha(pixels, flag))
                };
                bench.layer("src").bitmap = image(alpha);
                bench.layer("dst").bitmap = image(!alpha);
                bench.layer("dst").remalloc = remalloc;
                bench
                    .run(
                        b"CGACT",
                        &[("ID", "src"), ("ID2", "dst")],
                        &[("SIZE", 1), ("SX", size), ("SY", size)],
                    )
                    .unwrap();
                let bitmap = bench.layer("dst").bitmap.as_ref().unwrap();
                assert_eq!(
                    bitmap.has_alpha(),
                    alpha == expected,
                    "{version} {remalloc} {size}"
                );
            }
        }
    }

    #[test]
    fn a_shrunk_remalloc_target_is_its_new_size_in_555() {
        // 4x4 shrinks to 2x2 inside its buffer. 3x3 is then no shrink, so it
        // takes a new buffer and drops the old tail.
        let mut bench = Bench::new(555);
        bench.layer("src").bitmap = Some(Bitmap::solid(8, 6, [1, 2, 3, 255]).unwrap());
        bench.layer("dst").bitmap = Some(yuris_host::surface(4, 4, [9; 4]).unwrap().into());
        bench.layer("dst").remalloc = true;
        for (size, length) in [(2, 64), (3, 36)] {
            bench
                .run(
                    b"CGACT",
                    &[("ID", "src"), ("ID2", "dst")],
                    &[("SIZE", 1), ("SX", size), ("SY", size)],
                )
                .unwrap();
            let bitmap = bench.layer("dst").bitmap.as_mut().unwrap();
            assert_eq!(bitmap.pixels_mut().unwrap().as_raw().len(), length);
        }
    }

    #[test]
    fn a_box_filter_asked_to_enlarge_is_reported() {
        // The engine divides by a zero step here.
        for (version, op, value) in [(247, "SIZE3", 1), (290, "SIZE4", 4), (500, "SIZE4", 4)] {
            let mut bench = Bench::new(version);
            bench.put("a", 0, [1, 2, 3, 255]);
            bench
                .run(
                    b"CGACT",
                    &[("ID", "a")],
                    &[(op, value), ("SX", 5), ("SY", 1)],
                )
                .unwrap();
            assert_eq!(bench.row("a", 0), [[1, 2, 3, 255]; 2]);
            assert_eq!(
                bench.stubs(),
                ["CGACT box filter cannot enlarge"],
                "{version}"
            );
        }
    }

    #[test]
    fn reverse_with_a_negative_extent_errors_before_replacing_the_destination() {
        let mut bench = Bench::new(481);
        bench.layer("src").bitmap = Some(Bitmap::solid(4, 4, [17, 31, 89, 255]).unwrap());
        let retained = [7, 149, 19, 255];
        bench.put("dst", 0, retained);
        for (start, end) in [("X", "X2"), ("Y", "Y2")] {
            let error = bench
                .run(
                    b"CGACT",
                    &[("ID", "src"), ("ID2", "dst")],
                    &[("REVERSE", 1), (start, 3), (end, 0)],
                )
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{start}");
            assert_eq!(bench.row("dst", 0), [retained; 2], "{start}");
            assert_eq!(bench.layer("src").bitmap.as_ref().unwrap().size(), (4, 4));
        }
        bench
            .run(
                b"CGACT",
                &[("ID", "src"), ("ID2", "dst")],
                &[("REVERSE", 1), ("X", 1), ("X2", 0)],
            )
            .unwrap();
        assert_eq!(bench.layer("dst").bitmap.as_ref().unwrap().size(), (0, 4));
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn c2_copy2_clamps_inclusive_endpoints_independently() {
        let mut bench = Bench::new(481);
        let source = Pixels::from_fn(4, 3, |x, y| {
            yuris_host::Pixel([(11 + 17 * x + 13 * y) as u8, 37, 91, 255])
        });
        bench.layer("src").bitmap = Some(source.into());
        bench.put("dst", 0, [3, 5, 7, 255]);
        bench
            .run(
                b"CGACT",
                &[("ID", "src"), ("ID2", "dst")],
                &[("COPY2", 1), ("X", 59), ("X2", 81), ("Y", -7), ("Y2", 1)],
            )
            .unwrap();
        let image = bench
            .layer("dst")
            .bitmap
            .as_mut()
            .unwrap()
            .pixels_mut()
            .unwrap();
        assert_eq!(image.dimensions(), (1, 2));
        assert_eq!(image.get_pixel(0, 0).0, [62, 37, 91, 255]);
        assert_eq!(image.get_pixel(0, 1).0, [75, 37, 91, 255]);
        bench
            .run(
                b"CGACT",
                &[("ID", "src"), ("ID2", "dst")],
                &[
                    ("COPY2", 1),
                    ("X", (1i64 << 32) - 5),
                    ("X2", 1),
                    ("Y", 1),
                    ("Y2", 91),
                ],
            )
            .unwrap();
        let image = bench
            .layer("dst")
            .bitmap
            .as_mut()
            .unwrap()
            .pixels_mut()
            .unwrap();
        // Signed low-32 X clamps to the first column. Y2 clamps to the
        // final row, which is included along with the row above it.
        assert_eq!(image.dimensions(), (2, 2));
        assert_eq!(image.get_pixel(0, 0).0, [24, 37, 91, 255]);
        assert_eq!(image.get_pixel(1, 1).0, [54, 37, 91, 255]);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn c2_coverage_crop_geometry_of_an_empty_bitmap() {
        let command = VisualCommand {
            name: b"CGACT",
            operands: vec![VisualOperand::new(b"X", VisualResult::Integer(-17))],
        };
        for (width, height) in [(0, 3), (4, 0), (0, 0)] {
            let area = clamped_region(&command, width, height);
            assert_eq!((area.left, area.top, area.right, area.bottom), (0, 0, 0, 0));
        }
    }

    #[test]
    fn c2_coverage_copy2_installs_the_zero_width_cut_from_adjacent_endpoints() {
        let mut bench = Bench::new(481);
        bench.put("src", 0, [17, 31, 89, 255]);
        bench.put("dst", 0, [7, 149, 19, 255]);
        bench
            .run(
                b"CGACT",
                &[("ID", "src"), ("ID2", "dst")],
                &[("COPY2", 1), ("X", 1), ("X2", 0)],
            )
            .unwrap();
        // The native copy allocates and installs width X2-X+1, even
        // when the two inclusive endpoints give zero width.
        assert_eq!(bench.layer("dst").bitmap.as_ref().unwrap().size(), (0, 1));
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn c2_coverage_unavailable_cgact_fields_leave_the_named_layer_untouched() {
        let cases: &[(&str, &[u32])] = &[
            ("GRADATION", &[247, 290, 481, 500]),
            ("BLUR6", &[247, 290, 500]),
            ("SIZE4", &[247]),
            ("SIZE5", &[247]),
            ("RECTPAINT2", &[247]),
            ("RECTPAINT3", &[247]),
        ];
        let untouched = [17, 91, 59, 113];
        for (op, versions) in cases {
            for &version in *versions {
                let mut bench = Bench::new(version);
                bench.put("src", 0, [11, 53, 131, 255]);
                bench.put("dst", 0, untouched);
                bench
                    .run(
                        b"CGACT",
                        &[("ID", "src"), ("ID2", "dst")],
                        &[(op, 1), ("SX", 1), ("SY", 1)],
                    )
                    .unwrap();
                let output = bench.layer("dst").bitmap.as_ref().unwrap();
                assert_eq!(output.size(), (2, 1), "{version} {op}");
                assert_eq!(bench.row("dst", 0), [untouched; 2], "{version} {op}");
            }
        }
    }

    #[test]
    fn c2_coverage_resize_dispatch_uses_the_low_byte_and_the_shared_worker_table() {
        let mut bench = Bench::new(481);
        let input = Pixels::from_fn(3, 1, |x, _| {
            yuris_host::Pixel([[11, 71, 139][x as usize], 37, 91, 255])
        });
        bench.layer("src").bitmap = Some(input.into());
        for (op, mode, expected) in [
            ("SIZE2", 257, [11, 139]),
            ("SIZE2", -10, [11, 71]),
            ("SIZE3", 257, [11, 115]),
            ("SIZE3", 2, [201, 201]),
            ("SIZE5", 0, [201, 201]),
        ] {
            bench.put("dst", 0, [201, 37, 91, 255]);
            bench
                .run(
                    b"CGACT",
                    &[("ID", "src"), ("ID2", "dst")],
                    &[(op, mode), ("SX", 2), ("SY", 1)],
                )
                .unwrap();
            // The long SIZE2 path reaches the final endpoint. Mode -10
            // dispatches nearest (0x0a), whose second sample is index 1.
            // The cubic second pixel divides (-32*11+160*71+160*139) by 288.
            assert_eq!(
                bench.row("dst", 0).map(|rgba| rgba[0]),
                expected,
                "{op}={mode}"
            );
        }
    }

    #[test]
    fn c2_coverage_rotation_rejects_even_a_zero_crop_endpoint() {
        for (version, op) in [(481, "ROTATION"), (555, "ROTATION2")] {
            let mut bench = Bench::new(version);
            let old = [31, 43, 71, 255];
            bench.put("src", 0, old);
            let error = bench
                .run(
                    b"CGACT",
                    &[("ID", "src")],
                    &[(op, 1), ("SET", 180), ("X", 0)],
                )
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(bench.row("src", 0), [old; 2]);
        }
    }

    #[test]
    fn c2_coverage_effect_set_limits_are_checked_before_channel_narrowing() {
        for (op, set) in [
            ("MEIDO", 0x100_0000),
            ("MEIDO", -1),
            ("SAIDO", 65_536),
            ("BLUR6", -65_536),
        ] {
            let mut bench = Bench::new(481);
            let old = [17, 97, 101, 43];
            bench.put("src", 0, [31, 43, 71, 255]);
            bench.put("dst", 0, old);
            let error = bench
                .run(
                    b"CGACT",
                    &[("ID", "src"), ("ID2", "dst")],
                    &[(op, 1), ("SET", set)],
                )
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(bench.row("dst", 0), [old; 2]);
        }
    }

    #[test]
    fn c2_coverage_mosaic_uses_the_native_row_orientation() {
        for (version, expected) in [
            (247, [33, 33, 117]),
            (290, [33, 33, 117]),
            (481, [11, 86, 86]),
        ] {
            let mut bench = Bench::new(version);
            let input = Pixels::from_fn(1, 3, |_, y| {
                yuris_host::Pixel([[11, 55, 117][y as usize], 37, 91, 255])
            });
            bench.layer("src").bitmap = Some(input.into());
            bench
                .run(b"CGACT", &[("ID", "src")], &[("MOSAIC", 1), ("SET", 2)])
                .unwrap();
            let output = bench.layer("src").bitmap.as_ref().unwrap();
            // The two native bottom-up builds share the top cell. In
            // the top-down build the first visible row is a cell of its own.
            assert_eq!(
                [0, 1, 2].map(|y| texel(output, 0, y)[0]),
                expected,
                "{version}"
            );
        }
    }

    #[test]
    fn c2_resize_margins_keep_signed_edges_and_native_padding() {
        let padding = [128, 128, 128, 0];
        for version in [290, 481, 500, 555] {
            let keeps_alpha = matches!(version, 290 | 500);
            let [left, top, right, bottom] = if keeps_alpha {
                ["LEFT", "TOP", "RIGHT", "BOTTOM"]
            } else {
                ["X", "Y", "X2", "Y2"]
            };
            for source_alpha in [false, true] {
                let mut bench = Bench::new(version);
                let image = Pixels::from_fn(5, 3, |x, y| {
                    yuris_host::Pixel([(17 + 11 * x + 7 * y) as u8, 61, 91, 231])
                });
                bench.layer("src").bitmap = Some(Bitmap::with_native_alpha(image, source_alpha));
                bench
                    .run(
                        b"CGACT",
                        &[("ID", "src"), ("ID2", "dst")],
                        &[
                            ("RESIZE", 0),
                            (left, -2),
                            (top, 1),
                            (right, 1),
                            (bottom, -1),
                        ],
                    )
                    .unwrap();
                let bitmap = bench.layer("dst").bitmap.as_mut().unwrap();
                let alpha = bitmap.has_alpha();
                let pixels = bitmap.pixels_mut().unwrap();
                assert_eq!(pixels.dimensions(), (4, 3), "{version}");
                assert_eq!(
                    (alpha, pixels.get_pixel(0, 0).0),
                    (source_alpha || !keeps_alpha, padding),
                    "{version} {source_alpha}"
                );
                assert_eq!(pixels.get_pixel(0, 1).0, [39, 61, 91, 231], "{version}");
                assert_eq!(pixels.get_pixel(2, 2).0, [68, 61, 91, 231], "{version}");
                assert_eq!(pixels.get_pixel(3, 2).0, padding, "{version}");
                assert!(bench.stubs().is_empty());
            }
        }
    }

    #[test]
    fn c2_saturation_uses_the_crop_and_leaves_the_other_layer_untouched() {
        let mut bench = Bench::new(481);
        bench.put("src", 0, [17, 81, 211, 73]);
        bench.put("dst", 0, [11, 15, 17, 255]);
        bench
            .run(
                b"CGACT",
                &[("ID", "src"), ("ID2", "dst")],
                &[("SAIDO", 0), ("SET", 0), ("X", 319)],
            )
            .unwrap();
        assert_eq!(bench.row("src", 0), [[17, 81, 211, 73]; 2]);
        let result = bench
            .layer("dst")
            .bitmap
            .as_mut()
            .unwrap()
            .pixels_mut()
            .unwrap();
        assert_eq!(result.dimensions(), (1, 1));
        assert_eq!(result.get_pixel(0, 0).0, [103, 103, 103, 73]);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn a_named_555_gradation_crops_metadata_and_marks_both_layers() {
        let mut bench = Bench::new(555);
        let source = Pixels::from_fn(5, 2, |x, y| {
            yuris_host::Pixel([(19 + 5 * y + x) as u8, 37, 111, 200])
        });
        bench.layer("src").bitmap = Some(Bitmap::with_native_alpha(source, false));
        bench.put("dst", 0, [208, 59, 47, 255]);
        bench
            .run(
                b"CGACT",
                &[("ID", "src"), ("ID2", "dst")],
                &[
                    ("GRADATION", 1),
                    ("SET", 0),
                    ("SET2", 4),
                    ("X", 1),
                    ("X2", 3),
                ],
            )
            .unwrap();
        let source = bench.layer("src").bitmap.as_ref().unwrap();
        assert!(source.has_alpha());
        assert_eq!(texel(source, 3, 0), [22, 37, 111, 200]);
        let destination = bench.layer("dst").bitmap.as_ref().unwrap();
        assert_eq!(destination.size(), (3, 2));
        assert!(destination.has_alpha());
        assert_eq!(texel(destination, 0, 1), [22, 37, 111, 50]);
    }

    #[test]
    fn c2_gradation_selects_rows_and_uses_raw_signed_slope_endpoints() {
        let mut bench = Bench::new(555);
        bench.layer("src").bitmap = Some(Bitmap::solid(4, 3, [17, 81, 211, 141]).unwrap());
        bench
            .run(
                b"CGACT",
                &[("ID", "src")],
                &[
                    ("GRADATION", 1),
                    ("SET", -1),
                    ("SET2", 2),
                    ("X", 2),
                    ("Y", 1),
                    ("Y2", 1),
                ],
            )
            .unwrap();
        let image = bench
            .layer("src")
            .bitmap
            .as_mut()
            .unwrap()
            .pixels_mut()
            .unwrap();
        assert_eq!(image.dimensions(), (4, 3));
        assert_eq!(image.get_pixel(0, 0).0, [17, 81, 211, 141]);
        assert_eq!(image.get_pixel(0, 1).0, [17, 81, 211, 94]);
        assert_eq!(image.get_pixel(1, 1).0, [17, 81, 211, 47]);
        assert_eq!(image.get_pixel(2, 1).0, [17, 81, 211, 0]);
        assert_eq!(image.get_pixel(0, 2).0, [17, 81, 211, 141]);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn c2_mosaic_rejects_the_presence_of_even_a_zero_endpoint() {
        let mut bench = Bench::new(247);
        bench.put("src", 0, [17, 81, 211, 73]);
        assert!(
            bench
                .run(
                    b"CGACT",
                    &[("ID", "src")],
                    &[("MOSAIC", 1), ("SET", 3), ("X", 0)]
                )
                .is_err()
        );
    }

    #[test]
    fn fixed_size2_uses_inclusive_default_source_end() {
        let mut bench = Bench::new(555);
        let source = yuris_host::Pixels::from_fn(5, 3, |x, y| {
            yuris_host::Pixel([(13 + 11 * x + 7 * y) as u8, 37, 91, 255])
        });
        bench.layer("crop").bitmap = Some(source.into());
        bench
            .run(
                b"CGACT",
                &[("ID", "crop")],
                &[("SIZE2", 1), ("FX", 25), ("FSX", 301), ("FSY", 100)],
            )
            .unwrap();
        let image = bench
            .layer("crop")
            .bitmap
            .as_mut()
            .unwrap()
            .pixels_mut()
            .unwrap();
        assert_eq!(image.dimensions(), (3, 1));
        assert_eq!(image.get_pixel(2, 0).0, [52, 37, 91, 255]);
    }

    #[test]
    fn fixed_size2_crops_with_signed_hundredths_and_truncates_destination_extent() {
        for version in [481, 555] {
            let mut bench = Bench::new(version);
            let mut source = yuris_host::surface(7, 9, [0; 4]).unwrap();
            for (x, y, pixel) in source.enumerate_pixels_mut() {
                *pixel = yuris_host::Pixel([
                    (5 + 13 * x + 7 * y) as u8,
                    (211 - 17 * x - 11 * y) as u8,
                    (23 + 25 * x + 9 * y) as u8,
                    255,
                ]);
            }
            bench.layer("crop").bitmap = Some(source.into());
            bench
                .run(
                    b"CGACT",
                    &[("ID", "crop")],
                    &[
                        ("SIZE2", 1),
                        ("FX", 125),
                        ("FY", 175),
                        ("FX2", 535),
                        ("FY2", 735),
                        ("FSX", 351),
                        ("FSY", 559),
                        ("SX", 7),
                        ("SY", 9),
                    ],
                )
                .unwrap();
            let image = bench
                .layer("crop")
                .bitmap
                .as_mut()
                .unwrap()
                .pixels_mut()
                .unwrap();
            assert_eq!(image.dimensions(), (3, 5));
            let expected = match ResizePass::for_host() {
                ResizePass::Worker => [35, 166, 74, 254],
                ResizePass::Scalar => [35, 165, 74, 255],
            };
            assert_eq!(image.get_pixel(0, 0).0, expected);
            assert!(bench.stubs().is_empty());
        }
    }

    #[cfg(windows)]
    #[test]
    fn font_bank_text_command_uses_the_selected_style_on_id() {
        let mut bench = Bench::new(481);
        bench.layer("source").bitmap = Some(Bitmap::solid(36, 29, [0; 4]).unwrap());
        bench.layer("other").bitmap = Some(Bitmap::solid(36, 29, [41, 52, 63, 255]).unwrap());
        let base = [
            ("SX", 17),
            ("SY", 11),
            ("COLOR", 0x914b1c),
            ("GRADATION", 0),
            ("ANTIALIASING", 0),
            ("DRAWMODE", 1),
        ];
        bench.run(b"FONT", &[("NAME", "Arial")], &base).unwrap();
        let bank = [
            ("BNO", 7),
            ("SX", 19),
            ("SY", 17),
            ("COLOR", 0x3897da),
            ("GRADATION", 0),
            ("ANTIALIASING", 0),
            ("DRAWMODE", 1),
        ];
        bench.run(b"FONT", &[("NAME", "Arial")], &bank).unwrap();
        let text = [("ID", "source"), ("ID2", "other"), ("SETSTR", "M")];
        bench
            .run(
                b"CGACT",
                &text,
                &[("TEXT", 0), ("BNO", 7), ("X", 3), ("Y", 5)],
            )
            .unwrap();
        bench
            .run(b"CGACT", &text, &[("TEXT", 1), ("X", 19), ("Y", 5)])
            .unwrap();
        let other = bench
            .layer("other")
            .bitmap
            .as_mut()
            .unwrap()
            .pixels_mut()
            .unwrap();
        assert!(other.pixels().all(|pixel| pixel.0 == [41, 52, 63, 255]));
        let source = bench
            .layer("source")
            .bitmap
            .as_mut()
            .unwrap()
            .pixels_mut()
            .unwrap();
        assert!(source.pixels().any(|pixel| pixel.0 == [56, 151, 218, 255]));
        assert!(source.pixels().any(|pixel| pixel.0 == [145, 75, 28, 255]));
        assert!(bench.stubs().is_empty());
        assert!(bench.run(b"FONT", &[], &[("BNO", 8)]).is_err());
    }

    #[test]
    fn font_bank_and_rotation_are_consumed_by_modern_font() {
        for version in [481, 555] {
            let mut bench = Bench::new(version);
            bench
                .run(
                    b"FONT",
                    &[],
                    &[("BNO", 3), ("SX", 17), ("SY", 9), ("ROTATION", 3)],
                )
                .unwrap();
            assert!(bench.stubs().is_empty(), "{:?}", bench.stubs());
        }
    }

    #[test]
    fn transition_operands_outside_their_usual_range_do_not_stop_the_script() {
        for version in [247, 290, 481, 500, 555] {
            let mut bench = Bench::new(version);
            bench.layer("a").bitmap = Some(Bitmap::solid(1, 1, [8, 8, 8, 255]).unwrap());
            for texture in [-1, 2, 256] {
                bench.cg(&[("ID", "a")], &[("TEX", texture)]).unwrap();
                assert!(!bench.layer("a").transition.texture.enabled);
            }
            for (precision, stored) in [(257, 257), (-1, -1), (65536, 0), (40000, -25536)] {
                bench.cg(&[("ID", "a")], &[("TA", precision)]).unwrap();
                assert_eq!(bench.layer("a").transition.precision, stored);
            }
        }
    }

    #[test]
    fn mid_binds_a_live_mask_in_247_and_copies_alpha_in_later_versions() {
        for (version, alpha, size) in [
            (247, 255, 1),
            (290, 90, 1),
            (500, 90, 1),
            (481, 90, 1),
            (555, 90, 1),
            (247, 255, 2),
        ] {
            let mut bench = Bench::new(version);
            bench.layer("mask").bitmap = Some(Bitmap::solid(size, 1, [10, 20, 90, 255]).unwrap());
            bench.layer("a").bitmap = Some(Bitmap::solid(1, 1, [1, 2, 3, 255]).unwrap());
            bench.cg(&[("ID", "a"), ("MID", "mask")], &[]).unwrap();
            let frame = bench
                .layer("a")
                .bitmap
                .clone()
                .unwrap()
                .pixels_mut()
                .unwrap()
                .clone();
            assert_eq!(frame.get_pixel(0, 0).0, [1, 2, 3, alpha], "{version}");
            assert!(bench.stubs().is_empty(), "{version}");
            // An empty name binds nothing in any version.
            let mut bench = Bench::new(version);
            bench.layer("a").bitmap = Some(Bitmap::solid(1, 1, [1, 2, 3, 255]).unwrap());
            bench.cg(&[("ID", "a"), ("MID", "")], &[]).unwrap();
            assert!(bench.stubs().is_empty(), "{version}");
        }
        for version in [290, 481, 500, 555] {
            let mut bench = Bench::new(version);
            bench.layer("mask").bitmap = Some(Bitmap::solid(2, 1, [0; 4]).unwrap());
            bench.layer("a").bitmap = Some(Bitmap::solid(1, 1, [0; 4]).unwrap());
            assert!(bench.cg(&[("ID", "a"), ("MID", "mask")], &[]).is_err());
        }
    }

    #[test]
    fn a_missing_group_name_does_not_invent_a_transition_mask() {
        for mask in ["set/", "set", ""] {
            let mut bench = Bench::new(481);
            bench.put("a", 0, [81, 43, 100, 255]);
            bench
                .cg(&[("ID", "a"), ("TID", mask)], &[("T", 17), ("TA", 256)])
                .unwrap();
            assert_eq!(
                bench.graphics.draw().unwrap().get_pixel(1, 0).0,
                [81, 43, 100, 255]
            );
            assert!(bench.stubs().is_empty(), "{mask:?}");
        }
    }

    #[test]
    fn tid_reads_a_hidden_groups_composited_children() {
        let mut bench = Bench::new(481);
        bench
            .cg(&[("ID", "mask/")], &[("SX", 2), ("SY", 1), ("E", 0)])
            .unwrap();
        bench.layer("mask/back").bitmap = Some(
            Pixels::from_fn(2, 1, |x, _| {
                yuris_host::Pixel(if x == 0 {
                    [13, 255, 251, 255]
                } else {
                    [245, 55, 183, 255]
                })
            })
            .into(),
        );
        bench.put("sprite", 0, [81, 43, 100, 255]);
        bench
            .cg(
                &[("ID", "sprite"), ("TID", "mask/")],
                &[("TA", 256), ("T", 17)],
            )
            .unwrap();
        let output = bench.graphics.draw().unwrap();
        assert_eq!(output.get_pixel(0, 0).0, [81, 43, 100, 255]);
        assert_eq!(output.get_pixel(1, 0).0, [0, 0, 0, 255]);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn c2_tid_reads_a_layer_sets_stored_bitmap() {
        let mut bench = Bench::new(481);
        let mask = Pixels::from_fn(2, 1, |x, _| {
            yuris_host::Pixel(if x == 0 {
                [13, 255, 251, 91]
            } else {
                [245, 55, 183, 89]
            })
        });
        bench.layer("mask/").bitmap = Some(mask.into());
        bench.put("sprite", 0, [81, 43, 100, 255]);
        bench.cg(&[("ID", "mask/")], &[("E", 0)]).unwrap();
        bench
            .cg(
                &[("ID", "sprite"), ("TID", "mask/")],
                &[("TA", 256), ("T", 17)],
            )
            .unwrap();
        let output = bench.graphics.draw().unwrap();
        assert_eq!(output.get_pixel(0, 0).0, [81, 43, 100, 255]);
        assert_eq!(output.get_pixel(1, 0).0, [0, 0, 0, 255]);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn c2_file_size_copies_overlapping_pixels_to_an_opaque_black_canvas() {
        let mut bench = Bench::new(481);
        let image = Pixels::from_fn(5, 3, |x, y| {
            yuris_host::Pixel([(17 + 11 * x + 7 * y) as u8, 29, 73, 91])
        });
        bench.graphics.cache.insert(b"a.png".to_vec(), image.into());
        let file = [("ID", "a"), ("FILE", "a.png")];
        bench.cg(&file, &[("SX", 3), ("SY", 5)]).unwrap();
        let out = bench
            .layer("a")
            .bitmap
            .as_mut()
            .unwrap()
            .pixels_mut()
            .unwrap();
        assert_eq!(out.dimensions(), (3, 5));
        assert_eq!(out.get_pixel(2, 2).0, [53, 29, 73, 91]);
        assert_eq!(out.get_pixel(2, 3).0, [0, 0, 0, 255]);
        assert!(bench.stubs().is_empty());
        for size in [[("SX", 3), ("SY", -1)], [("SX", -1), ("SY", 5)]] {
            assert!(bench.cg(&file, &size).is_err());
        }
        bench.cg(&file, &[("SX", -1), ("SY", -1)]).unwrap();
        assert_eq!(bench.layer("a").bitmap.as_ref().unwrap().size(), (5, 3));
        // A layer set takes the size as its clip.
        let mut bench = Bench::new(481);
        bench
            .cg(&[("ID", "a/"), ("FILE", "")], &[("SX", 1)])
            .unwrap();
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn c2_missing_optional_file_uses_the_same_pixel_as_an_empty_name() {
        let mut bench = Bench::new(481);
        let cg = |bench: &mut Bench, file| bench.cg(&[("ID", "a"), ("FILE", file)], &[]);
        cg(&mut bench, "__yuris_fixture_missing_no_extension").unwrap();
        assert_eq!(bench.layer("a").bitmap.as_ref().unwrap().size(), (1, 1));
        assert_eq!(
            bench.graphics.draw().unwrap().get_pixel(0, 0).0,
            [128, 128, 128, 255]
        );
        assert!(!bench.layer("a").bitmap.as_ref().unwrap().has_alpha());
        assert_eq!(
            bench
                .layer("a")
                .bitmap
                .as_mut()
                .unwrap()
                .pixels_mut()
                .unwrap()
                .get_pixel(0, 0)
                .0,
            [128, 128, 128, 0]
        );
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn a_single_file_dimension_reports_a_fatal_error() {
        for version in VERSIONS {
            for field in ["SX", "SY"] {
                let mut bench = Bench::new(version);
                bench.put("a", 0, [53, 107, 173, 255]);
                let error = bench
                    .cg(&[("ID", "a"), ("FILE", "")], &[(field, 7), ("A", 156)])
                    .unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::InvalidData);
                assert!(error.to_string().contains("requires SX and SY together"));
                let layer = bench.layer("a");
                assert_eq!(
                    (layer.bitmap.as_ref().unwrap().size(), layer.opacity),
                    ((2, 1), 256)
                );
            }
        }
    }

    #[test]
    fn a_missing_file_replaces_the_bitmap_whatever_its_extension() {
        for version in VERSIONS {
            for file in ["__missing.png", "__missing.ext", "__missing"] {
                let mut bench = Bench::new(version);
                bench.put("a", 0, [200, 10, 20, 255]);
                let result = bench.cg(&[("ID", "a"), ("FILE", file)], &[("A", 128)]);
                let layer = bench.layer("a");
                let image = layer.bitmap.as_ref().unwrap();
                if version == 247 {
                    let error = result.unwrap_err();
                    assert_eq!(error.kind(), io::ErrorKind::NotFound);
                    assert_eq!((image.size(), layer.opacity), ((2, 1), 256));
                    assert!(bench.stubs().is_empty());
                } else {
                    result.unwrap();
                    assert_eq!((image.size(), layer.opacity), ((1, 1), 128));
                    assert!(!image.has_alpha());
                    assert_eq!(texel(image, 0, 0), [128, 128, 128, 0]);
                    assert!(bench.stubs().is_empty());
                }
            }
        }
    }

    #[test]
    fn c2_copy_from_a_missing_node_or_no_bitmap_does_not_change_the_destination() {
        let mut bench = Bench::new(481);
        bench.put("dst", 0, [3, 5, 7, 255]);
        bench.layer("no-pixels");
        for source in ["missing", "no-pixels"] {
            bench
                .run(b"CGACT", &[("ID", source), ("ID2", "dst")], &[("COPY2", 1)])
                .unwrap();
            assert_eq!(bench.row("dst", 0), [[3, 5, 7, 255]; 2]);
            assert!(bench.stubs().is_empty());
        }
    }

    #[test]
    fn c2_fixed_layer_position_updates_integer_coordinates() {
        for version in [481, 500, 555] {
            let mut bench = Bench::new(version);
            bench.put("a", 0, [9, 19, 29, 255]);
            bench
                .cg(
                    &[("ID", "a")],
                    &[("X", 7), ("Y", 3), ("FX", -193), ("FY", 277)],
                )
                .unwrap();
            assert_eq!(bench.layer("a").position, (-1, 2), "{version}");
            assert!(bench.stubs().is_empty());
        }
    }

    #[test]
    fn software_backend_does_not_upload_a_texture() {
        for version in [481, 555] {
            let mut bench = Bench::new(version);
            bench.put("src", 0, [21, 121, 61, 255]);
            bench.cg(&[("ID", "src")], &[("TEX", 1)]).unwrap();
            assert!(bench.layer("src").texture.is_none(), "{version}");
            assert!(!bench.layer("src").transition.texture.enabled);
            assert!(bench.stubs().is_empty());
        }
    }

    #[test]
    fn software_backend_does_not_copy_or_capture_existing_textures() {
        let mut bench = Bench::new(555);
        let old = [216, 13, 7, 255];
        let other = [54, 19, 91, 255];
        bench.layer("target").bitmap = Some(Bitmap::solid(64, 48, old).unwrap());
        for (id, color) in [("src", other), ("dest", old)] {
            bench.put(id, 0, color);
            let layer = bench.layer(id);
            layer.texture = Some(Texture::upload(layer.bitmap.as_ref().unwrap()));
        }
        bench.cg(&[("ID", "dest")], &[("E", 0)]).unwrap();
        bench
            .cg(&[("ID", "target")], &[("DXBUF", 1), ("E", 0)])
            .unwrap();
        assert_eq!(bench.graphics.capture, Some(("target".into(), 0)));
        bench.cg(&[("ID", "src")], &[("DXDRAW", 0)]).unwrap();
        assert_eq!(bench.row("target", 0).first(), Some(&old));

        bench
            .run(
                b"CGACT",
                &[("ID", "src"), ("ID2", "dest")],
                &[("TEXCOPY", 0)],
            )
            .unwrap();
        assert_eq!(
            texel(bench.layer("dest").texture.as_ref().unwrap().bitmap(), 0, 0),
            old
        );
        bench
            .run(
                b"CGACT",
                &[("ID", "src"), ("ID2", "dest")],
                &[("TEXSSCOPY", 0)],
            )
            .unwrap();
        assert_eq!(bench.row("dest", 0), [old; 2]);

        bench.cg(&[("ID", "src")], &[("DXBUF", 0)]).unwrap();
        assert!(bench.graphics.capture.is_none());
    }

    #[test]
    fn c2_texcopy_refreshes_the_uploaded_pixels_without_touching_the_cpu_bitmap() {
        let mut bench = Bench::new(555);
        bench.graphics.texture_backend = true;
        let old = [113, 47, 17, 255];
        let new = [19, 103, 79, 255];
        bench.put("a", 0, old);
        bench.put("b", 0, new);
        bench.cg(&[("ID", "b")], &[("E", 0)]).unwrap();
        bench
            .run(b"CGACT", &[("ID", "b"), ("ID2", "a")], &[("TEXCOPY", 0)])
            .unwrap();
        assert!(bench.layer("a").texture.is_none());
        bench.cg(&[("ID", "a")], &[("TEX", 1)]).unwrap();
        assert_eq!(bench.graphics.draw().unwrap().get_pixel(0, 0).0, old);
        bench
            .run(b"CGACT", &[("ID", "b"), ("ID2", "a")], &[("TEXCOPY", 0)])
            .unwrap();
        assert_eq!(bench.row("a", 0), [old; 2]);
        assert_eq!(bench.graphics.draw().unwrap().get_pixel(0, 0).0, new);
        bench.cg(&[("ID", "a")], &[("TEX", 0)]).unwrap();
        assert_eq!(bench.graphics.draw().unwrap().get_pixel(0, 0).0, new);
        bench.cg(&[("ID", "a")], &[("TEX", 1)]).unwrap();
        assert_eq!(bench.graphics.draw().unwrap().get_pixel(0, 0).0, old);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn four_leaf_mid_is_live_and_reads_three_inverse_channels() {
        let mut bench = Bench::new(247);
        bench.put("base", 0, [201, 43, 137, 255]);
        bench.put("src", 0, [40, 142, 108, 0]);
        bench.put("mask", 0, [255, 255, 255, 255]);
        bench.put("mask", 3, [17, 121, 239, 0]);
        bench.cg(&[("ID", "mask")], &[("E", 0)]).unwrap();
        bench.cg(&[("ID", "mask")], &[("NO", 3), ("E", 0)]).unwrap();
        bench
            .cg(
                &[("ID", "src"), ("MID", "mask")],
                &[("X", -1), ("Z", 1), ("A", 173), ("MNO", 3)],
            )
            .unwrap();
        assert_eq!(
            bench.graphics.draw().unwrap().get_pixel(0, 0).0,
            [99, 78, 136, 255]
        );
        bench.put("mask", 3, [255, 255, 255, 255]);
        assert_eq!(
            bench.graphics.draw().unwrap().get_pixel(0, 0).0,
            [201, 43, 137, 255]
        );
        let mut source = bench.layer("src").bitmap.take().unwrap();
        for pixel in source.pixels_mut().unwrap().pixels_mut() {
            pixel[3] = 89;
        }
        source.mark_alpha();
        bench.layer("src").bitmap = Some(source);
        bench.cg(&[("ID", "src")], &[("ME", 0)]).unwrap();
        let pixel = bench.graphics.draw().unwrap().get_pixel(0, 0).0;
        assert_ne!(pixel, [201, 43, 137, 255]);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn display_draw_selects_the_native_marked_add_rows() {
        for (version, expected) in [(481, [236, 136, 176, 255]), (500, [237, 136, 177, 255])] {
            let mut bench = Bench::new(version);
            bench.layer("base").bitmap = Some(Bitmap::solid(1, 1, [200, 75, 17, 255]).unwrap());
            bench.layer("src").bitmap = Some(Bitmap::with_native_alpha(
                yuris_host::surface(1, 1, [173, 91, 237, 255]).unwrap(),
                true,
            ));
            bench
                .cg(&[("ID", "src")], &[("Z", 1), ("A", 173), ("MODE", 1)])
                .unwrap();
            assert_eq!(
                bench.graphics.draw().unwrap().get_pixel(0, 0).0,
                expected,
                "{version}"
            );
        }
    }

    #[test]
    fn a_modern_merge2_keeps_layer_opacity_and_uses_native_destination_alpha() {
        for (version, expected) in [(481, [104, 95, 190, 147]), (500, [104, 94, 189, 148])] {
            let mut bench = Bench::new(version);
            let dst = [33, 123, 245, 181];
            bench.layer("dst").bitmap = Some(Bitmap::with_native_alpha(
                yuris_host::surface(3, 1, dst).unwrap(),
                false,
            ));
            bench.layer("src").bitmap = Some(Bitmap::with_native_alpha(
                yuris_host::surface(1, 1, [199, 57, 117, 95]).unwrap(),
                false,
            ));
            bench.cg(&[("ID", "dst")], &[("A", 159)]).unwrap();
            bench
                .cg(&[("ID", "src")], &[("A", 173), ("MODE", 6)])
                .unwrap();
            bench
                .run(
                    b"CGACT",
                    &[("ID", "src"), ("ID2", "dst")],
                    &[("MERGE2", 1), ("X", (1_i64 << 32) + 1)],
                )
                .unwrap();
            let layer = bench.layer("dst");
            assert_eq!(layer.opacity, 159);
            let bitmap = layer.bitmap.as_ref().unwrap();
            assert!(bitmap.has_alpha());
            assert_eq!(texel(bitmap, 0, 0), dst);
            assert_eq!(texel(bitmap, 1, 0), expected);
            assert_eq!(texel(bitmap, 2, 0), dst);
        }
    }

    #[test]
    fn c2_cg_mode_minimum_and_difference_apply_the_native_alpha_shift() {
        for (mode, expected) in [(7, [160, 62, 64, 255]), (8, [178, 86, 62, 255])] {
            let mut bench = Bench::new(555);
            bench.put("below", 0, [221, 62, 83, 255]);
            bench.put("above", 0, [91, 177, 43, 137]);
            bench
                .cg(&[("ID", "above")], &[("Z", 1), ("A", 223), ("MODE", mode)])
                .unwrap();
            assert_eq!(bench.graphics.draw().unwrap().get_pixel(0, 0).0, expected);
            assert!(bench.stubs().is_empty());
        }
    }

    #[test]
    fn a_500_device_capture_uses_the_selected_layer_and_an_opaque_clear() {
        let mut bench = Bench::new(500);
        bench.graphics.texture_backend = true;
        bench.put("capture", 0, [111, 57, 93, 255]);
        bench.put("other", 0, [183, 71, 89, 255]);
        bench.cg(&[("ID", "other")], &[("DXBUF", 1)]).unwrap();
        bench.cg(&[("ID", "capture")], &[("DXDRAW", 0)]).unwrap();
        assert_eq!(bench.row("other", 0), [[183, 71, 89, 255]; 2]);
        let captured = bench.layer("capture").bitmap.as_ref().unwrap();
        assert_eq!(captured.size(), (64, 48));
        assert_eq!(texel(captured, 13, 7), [0, 0, 0, 255]);

        let capture = bench.layer("capture");
        capture.bitmap = Some(Bitmap::solid(4, 3, [197, 87, 31, 255]).unwrap());
        capture.texture = Some(Texture::upload(capture.bitmap.as_ref().unwrap()));
        bench
            .cg(&[("ID", "capture")], &[("X", 2), ("Y", 1), ("DXDRAW", 1)])
            .unwrap();
        let captured = bench.layer("capture").bitmap.as_ref().unwrap();
        assert_eq!(texel(captured, 3, 2), [197, 87, 31, 255]);
        assert_eq!(texel(captured, 8, 9), [0, 0, 0, 255]);
    }

    #[test]
    fn texture_readbacks_keep_the_last_programmed_mode_on_the_same_device() {
        let mut bench = Bench::new(555);
        bench.graphics.texture_backend = true;
        bench.put("src", 0, [108, 173, 229, 153]);
        bench.put("dst", 0, [9, 19, 29, 255]);
        let read = |bench: &mut Bench| {
            bench
                .run(
                    b"CGACT",
                    &[("ID", "src"), ("ID2", "dst")],
                    &[("TEXSSCOPY", 0)],
                )
                .unwrap();
            texel(bench.layer("dst").bitmap.as_ref().unwrap(), 0, 0)
        };
        bench
            .cg(&[("ID", "src")], &[("TEX", 1), ("MODE", 8)])
            .unwrap();
        assert_eq!(read(&mut bench), [0, 0, 0, 153]);
        bench.cg(&[("ID", "src")], &[("MODE", 2)]).unwrap();
        assert_eq!(read(&mut bench), [0; 4]);
        bench.cg(&[("ID", "src")], &[("MODE", 8)]).unwrap();
        assert_eq!(read(&mut bench), [0; 4]);
        bench.cg(&[("ID", "src")], &[("MODE", 98)]).unwrap();
        assert_eq!(read(&mut bench), [0; 4]);
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn texsscopy_uses_main_dimensions_and_ignores_the_sources_transition() {
        for version in [481, 555] {
            let mut bench = Bench::new(version);
            bench.graphics.texture_backend = true;
            bench.graphics.secondary.insert("side/".into(), (13, 7));
            let color = [63, 207, 159, 255];
            bench.put("side/a", 0, color);
            bench.put("mask", 0, [17, 51, 0, 255]);
            bench
                .cg(
                    &[("ID", "side/a"), ("TID", "mask")],
                    &[("TEX", 1), ("TA", 256), ("T", 9)],
                )
                .unwrap();
            bench
                .run(
                    b"CGACT",
                    &[("ID", "side/a"), ("ID2", "dst")],
                    &[("TEXSSCOPY", 0)],
                )
                .unwrap();
            let captured = bench.layer("dst").bitmap.as_ref().unwrap();
            assert_eq!(captured.size(), (64, 48));
            assert_eq!(texel(captured, 0, 0), color);

            bench.layer("side/a").texture = None;
            bench
                .run(
                    b"CGACT",
                    &[("ID", "side/a"), ("ID2", "dst")],
                    &[("TEXSSCOPY", 0)],
                )
                .unwrap();
            let captured = bench.layer("dst").bitmap.as_ref().unwrap();
            assert_eq!(captured.size(), (64, 48));
            assert_eq!(texel(captured, 0, 0), [0; 4]);
        }
    }

    #[test]
    fn c2_texture_readbacks_use_the_bound_target_and_the_requested_source() {
        let mut bench = Bench::new(555);
        bench.graphics.texture_backend = true;
        let color = [37, 109, 203, 255];
        bench.layer("capture").bitmap = Some(Bitmap::solid(64, 48, [0; 4]).unwrap());
        bench
            .cg(&[("ID", "capture")], &[("DXBUF", 1), ("E", 0)])
            .unwrap();
        bench.layer("a").bitmap = Some(Bitmap::solid(7, 5, color).unwrap());
        bench.put("b", 0, [199, 99, 11, 255]);
        bench
            .cg(&[("ID", "a")], &[("X", 3), ("Y", 5), ("TEX", 1)])
            .unwrap();
        bench.cg(&[("ID", "b")], &[("DXDRAW", 0)]).unwrap();
        assert_eq!(bench.row("b", 0), [[199, 99, 11, 255]; 2]);
        let read = |bench: &mut Bench, id| {
            let pixels = bench
                .layer(id)
                .bitmap
                .as_mut()
                .unwrap()
                .pixels_mut()
                .unwrap();
            (
                pixels.dimensions(),
                pixels.get_pixel(4, 6).0,
                pixels.get_pixel(0, 0).0,
            )
        };
        assert_eq!(read(&mut bench, "capture"), ((64, 48), color, [0; 4]));
        bench
            .run(b"CGACT", &[("ID", "a"), ("ID2", "b")], &[("TEXSSCOPY", 0)])
            .unwrap();
        assert_eq!(read(&mut bench, "b"), ((64, 48), color, [0; 4]));
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn c2_remalloc_keeps_the_old_backing_only_for_a_two_axis_shrink() {
        for (width, height, retained) in [(3, 2, true), (3, 5, false), (7, 2, false)] {
            let mut bench = Bench::new(555);
            let [w, h] = [7, 5];
            bench.layer("dst").bitmap =
                Some(yuris_host::surface(w, h, [81, 39, 37, 255]).unwrap().into());
            bench.layer("src").bitmap = Some(Bitmap::solid(8, 6, [113, 47, 17, 255]).unwrap());
            bench.cg(&[("ID", "dst")], &[("REMALLOC", 1)]).unwrap();
            bench
                .run(
                    b"CGACT",
                    &[("ID", "src"), ("ID2", "dst")],
                    &[("SIZE", 1), ("SX", width), ("SY", height)],
                )
                .unwrap();
            let out = bench
                .layer("dst")
                .bitmap
                .as_mut()
                .unwrap()
                .pixels_mut()
                .unwrap();
            assert_eq!(out.dimensions(), (width as u32, height as u32));
            assert_eq!(out.get_pixel(1, 0).0, [113, 47, 17, 255]);
            assert_eq!(
                out.as_raw().len(),
                4 * if retained { w * h } else { width * height } as usize
            );
            if retained {
                assert_eq!(
                    &out.as_raw()[4 * (width * height) as usize..][..4],
                    [81, 39, 37, 255]
                );
            }
            assert!(bench.stubs().is_empty());
        }
    }

    const VERSIONS: [u32; 5] = [247, 290, 481, 500, 555];

    impl Bench {
        fn put(&mut self, name: &str, number: i64, color: [u8; 4]) {
            let layer = self.graphics.scene.get_mut(name, number, true);
            layer.unwrap().unwrap().bitmap = Some(Bitmap::solid(2, 1, color).unwrap());
        }

        fn row(&self, name: &str, number: i64) -> [[u8; 4]; 2] {
            let layer = self.graphics.scene.get(name, number).unwrap();
            let mut bitmap = layer.bitmap.clone().unwrap();
            let pixels = bitmap.pixels_mut().unwrap();
            [0, 1].map(|x| pixels.get_pixel(x, 0).0)
        }
    }

    #[test]
    fn a_sized_empty_file_is_an_opaque_bitmap_in_every_version() {
        for version in VERSIONS {
            let mut bench = Bench::new(version);
            let size = [("SX", 3), ("SY", 2)];
            bench.cg(&[("ID", "a"), ("FILE", "")], &size).unwrap();
            bench.cg(&[("ID", "a/"), ("FILE", "")], &size).unwrap();
            let bitmap = bench.layer("a").bitmap.clone().unwrap();
            assert_eq!(bitmap.size(), (3, 2), "{version}");
            assert!(!bitmap.has_alpha());
            // The canvas is cleared to opaque black and then takes the 1x1
            // pixel that an empty name loads.
            let first = if version == 247 {
                [0, 0, 0, 255]
            } else {
                [128, 128, 128, 0]
            };
            assert_eq!(texel(&bitmap, 0, 0), first, "{version}");
            for (x, y) in [(1, 0), (2, 0), (0, 1), (2, 1)] {
                assert_eq!(texel(&bitmap, x, y), [0, 0, 0, 255], "{version}");
            }
            // A layer set keeps its 1x1 pixel and takes the size as its clip.
            let set = bench.layer("a/");
            assert_eq!(set.bitmap.as_ref().unwrap().size(), (1, 1));
            assert_eq!(set.clip, (Some(3), Some(2)));
        }
    }

    #[test]
    fn transition_operands_are_stored_with_their_layer_numbers() {
        for version in VERSIONS {
            let mut bench = Bench::new(version);
            bench.graphics.texture_backend = true;
            bench.put("a", 0, [0; 4]);
            let set = |bench: &mut Bench, text: &[(&str, &str)], numbers: &[(&str, i64)]| {
                let text = [&[("ID", "a")], text].concat();
                bench.cg(&text, numbers).unwrap();
                bench.layer("a").transition.clone()
            };
            let key = |name: &str, number| Some((name.to_owned(), number));
            let tid = [("TID", "M")];
            assert_eq!(set(&mut bench, &tid, &[]).mask, key("m", 0));
            let (field, slot) = match version {
                247 | 290 => ("TNO", 3),
                481 | 555 => ("TIDNO", 3),
                _ => ("T", 0),
            };
            assert_eq!(set(&mut bench, &tid, &[(field, 3)]).mask, key("m", slot));
            assert_eq!(set(&mut bench, &[], &[("T", 7)]).mask, key("m", slot));
            assert_eq!(set(&mut bench, &[("TID", "")], &[]).mask, None);
            for (given, stored) in [(300, 256), (-1, 0), (100, 100)] {
                assert_eq!(set(&mut bench, &[], &[("T", given)]).progress, stored);
            }
            assert_eq!(set(&mut bench, &[], &[("TA", 64)]).precision, 64);

            let textured = matches!(version, 481 | 555);
            let has_fade = matches!(version, 481 | 500 | 555);
            let only = |value| if has_fade { value } else { None };
            let fade = set(&mut bench, &[("FID", "N")], &[("TEX", 1), ("F", 300)]).texture;
            assert_eq!(fade.enabled, textured);
            assert_eq!(fade.target, only(key("n", 0)));
            assert_eq!(fade.progress, if has_fade { 256 } else { 0 });
            // TEX=0 leaves a textured layer as it is.
            let fade = set(&mut bench, &[], &[("TEX", 0), ("F", -1)]).texture;
            assert_eq!((fade.enabled, fade.progress), (textured, 0));
            assert_eq!(set(&mut bench, &[("FID", "")], &[]).texture.target, None);
        }
    }

    #[test]
    fn c2_mid_copies_the_mask_at_command_time() {
        for version in [290, 481, 500, 555] {
            let mut bench = Bench::new(version);
            bench.put("m", 0, [10, 20, 90, 255]);
            bench.put("a", 0, [1, 2, 3, 255]);
            bench.cg(&[("ID", "a"), ("MID", "m")], &[]).unwrap();
            bench.put("m", 0, [0; 4]);
            assert_eq!(bench.row("a", 0), [[1, 2, 3, 90]; 2]);
            // The mask is found by name only. CG does not read MNO.
            bench.put("m", 3, [10, 20, 64, 255]);
            bench.put("m", 0, [10, 20, 91, 255]);
            bench
                .cg(&[("ID", "a"), ("MID", "m")], &[("MNO", 3)])
                .unwrap();
            assert_eq!(bench.row("a", 0), [[1, 2, 3, 91]; 2]);
            assert_eq!(bench.stubs(), ["CG MNO"]);
            bench.put("m", 0, [0; 4]);
            for missing in ["", "absent"] {
                bench.cg(&[("ID", "a"), ("MID", missing)], &[]).unwrap();
                assert_eq!(bench.row("a", 0), [[1, 2, 3, 91]; 2]);
            }
        }
    }

    #[test]
    fn bitmap_transitions_use_every_numbered_operand() {
        let fresh = || {
            let mut bench = Bench::new(481);
            for (name, number, color) in [
                ("a", 1, [200, 0, 0, 255]),
                ("b", 2, [0, 100, 0, 255]),
                ("c", 3, [0, 0, 128, 255]),
                ("d", 4, [9, 9, 9, 255]),
            ] {
                bench.put(name, 0, [77, 88, 99, 255]);
                bench.put(name, number, color);
            }
            bench
        };
        let names = [("ID", "a"), ("ID2", "b"), ("ID3", "c"), ("ID4", "d")];
        let run = |bench: &mut Bench, count: usize, extra: &[(&str, i64)]| {
            let numbers = [("NO", 1), ("NO2", 2), ("NO3", 3), ("NO4", 4)];
            let numbers = [&numbers[..count], extra].concat();
            bench.run(b"CGACT", &names[..count], &numbers)
        };
        let (a, b, c) = ([200, 0, 0, 255], [0, 100, 0, 255], [0, 0, 128, 255]);
        for (extra, left, right) in [
            (&[("SET", 63)][..], [150, 25, 0, 255], [150, 25, 0, 255]),
            (&[("SET", 63), ("X", 1)], c, [150, 25, 0, 255]),
            (&[("SET", 63), ("X", -1)], [150, 25, 0, 255], c),
            (&[("SET", 63), ("Y", 1)], c, c),
            (&[("SET", -1)], a, a),
            (&[("SET", 255)], b, b),
            (&[("SET", 900)], b, b),
        ] {
            for value in [0, 1] {
                let mut bench = fresh();
                let extra = [&[("TRANSITION", value)], extra].concat();
                run(&mut bench, 3, &extra).unwrap();
                assert_eq!(bench.row("c", 3), [left, right], "{extra:?}");
                assert!(bench.stubs().is_empty());
                // IDNO2 and IDNO3 name the same numbers as NO2 and NO3.
                let mut bench = fresh();
                let numbers = [("IDNO", 1), ("IDNO2", 2), ("IDNO3", 3)];
                let numbers = [&numbers[..], &extra].concat();
                bench.run(b"CGACT", &names[..3], &numbers).unwrap();
                assert_eq!(bench.row("c", 3), [left, right], "{extra:?}");
            }
        }
        for (extra, result) in [
            // The mask is blue 128. Reverse progress 256 - 64 with SET2=64:
            // 4096 + 32*192 - 8192 + 192 + 1 = 2241, so the first bitmap shows.
            (&[("SET", 64), ("SET2", 64)][..], a),
            // 4096 + 32*64 - 8192 + 64 + 1 = -1983, so the second one does.
            (&[("SET", 192), ("SET2", 64)], b),
            // Without SET2 the first bitmap weighs 256 - 127 + 1 = 130:
            // 0 - ((-200 * 130) >> 8) and 100 - ((100 * 130) >> 8).
            (&[("SET", 127)], [102, 50, 0, 255]),
            (&[("SET", 0)], a),
            (&[("SET", 400)], b),
        ] {
            let mut bench = fresh();
            let extra = [&[("TRANSITION2", 1)], extra].concat();
            run(&mut bench, 4, &extra).unwrap();
            assert_eq!(bench.row("d", 4), [result; 2], "{extra:?}");
            assert_eq!(bench.row("c", 3), [c; 2]);
            assert!(bench.stubs().is_empty());
        }
        for (count, bad) in [
            (3, [("TRANSITION", 2), ("SET", 0)]),
            (3, [("TRANSITION", -1), ("SET", 0)]),
            (3, [("TRANSITION", 1), ("SET", -2)]),
            (4, [("TRANSITION2", 2), ("SET", 0)]),
            (4, [("TRANSITION2", 1), ("SET", -1)]),
        ] {
            assert!(run(&mut fresh(), count, &bad).is_err(), "{bad:?}");
        }
        for (name, number, count, op) in [
            ("b", 2, 3, "TRANSITION"),
            ("c", 3, 3, "TRANSITION"),
            ("c", 3, 4, "TRANSITION2"),
            ("d", 4, 4, "TRANSITION2"),
        ] {
            let mut bench = fresh();
            bench.graphics.scene.remove(name, Some(number));
            assert!(run(&mut bench, count, &[(op, 1), ("SET", 9)]).is_err());
        }
        for (count, op) in [(3, "TRANSITION"), (4, "TRANSITION2")] {
            let mut bench = fresh();
            bench.graphics.scene.remove("a", Some(1));
            run(&mut bench, count, &[(op, 1), ("SET", 9)]).unwrap();
            assert_eq!(bench.row("c", 3), [c; 2]);
        }
    }

    #[test]
    fn transition2_in_555_needs_one_other_name_and_creates_missing_images() {
        let run = |names: &[(&str, &str)], level: i64| {
            let mut bench = Bench::new(555);
            bench.put("a", 0, [201, 19, 57, 83]);
            // This layer has no bitmap.
            bench.graphics.scene.get_mut("b", 0, true).unwrap();
            let operands = [("TRANSITION2", 1), ("SET", level)];
            bench.run(b"CGACT", names, &operands).is_ok()
        };
        assert!(!run(&[("ID", "a")], 255));
        assert!(run(&[("ID", "a"), ("ID2", "b")], 255));
        assert!(run(&[("ID", "b"), ("ID2", "b"), ("ID3", "a")], -1));
        assert!(!run(&[], 255));
        assert!(run(&[("ID", "missing")], 255));
        for field in ["ID2", "ID3", "ID4"] {
            assert!(run(&[("ID", "a"), (field, "missing")], 255), "{field}");
            assert!(!run(&[("ID", "a"), (field, "g/")], 255), "{field}");
        }
    }

    #[test]
    fn transition2_is_a_noop_in_555_but_plain_transition_still_draws() {
        for version in [481, 555] {
            for masked in [false, true] {
                for value in [0, 1] {
                    let mut bench = Bench::new(version);
                    let colors = [
                        [201, 19, 57, 83],
                        [23, 173, 91, 149],
                        [97, 61, 128, 211],
                        [131, 47, 29, 71],
                    ];
                    for (name, color) in ["a", "b", "c", "d"].into_iter().zip(colors) {
                        bench.put(name, 0, color);
                    }
                    let operation = if masked { "TRANSITION2" } else { "TRANSITION" };
                    let names = [("ID", "a"), ("ID2", "b"), ("ID3", "c"), ("ID4", "d")];
                    bench
                        .run(
                            b"CGACT",
                            &names[..if masked { 4 } else { 3 }],
                            &[(operation, value), ("SET", 255)],
                        )
                        .unwrap();
                    let target = if masked { "d" } else { "c" };
                    let expected = if masked && version == 555 {
                        colors[3]
                    } else {
                        colors[1]
                    };
                    assert_eq!(
                        bench.row(target, 0),
                        [expected; 2],
                        "{version} {operation}={value}"
                    );
                    assert_eq!(bench.row("a", 0), [colors[0]; 2]);
                    assert_eq!(bench.row("b", 0), [colors[1]; 2]);
                    assert!(bench.stubs().is_empty());
                }
            }
        }
    }

    #[test]
    fn blur5_uses_the_inclusive_source_rectangle_and_two_integer_passes() {
        let mut bench = Bench::new(481);
        let mut pixels = yuris_host::surface(7, 8, [33, 74, 129, 0]).unwrap();
        pixels.put_pixel(3, 4, yuris_host::Pixel([7, 19, 51, 255]));
        bench.layer("ink").bitmap = Some(pixels.into());
        bench.put("blur", 2, [229; 4]);
        bench
            .run(
                b"CGACT",
                &[("ID", "ink"), ("ID2", "blur")],
                &[
                    ("IDNO2", 2),
                    ("BLUR5", 1),
                    ("SET", 1),
                    ("X", 1),
                    ("Y", 2),
                    ("X2", 5),
                    ("Y2", 6),
                ],
            )
            .unwrap();
        let mut bitmap = bench
            .graphics
            .scene
            .get("blur", 2)
            .unwrap()
            .bitmap
            .clone()
            .unwrap();
        assert_eq!(bitmap.size(), (5, 5));
        assert!(bitmap.has_alpha());
        let pixels = bitmap.pixels_mut().unwrap();
        // The native worker keeps the source stride of seven pixels. Only
        // the first two filtered taps at source row three fit this prefix.
        for y in 0..5 {
            for x in 0..5 {
                let alpha = if y == 4 && x >= 3 { 28 } else { 0 };
                assert_eq!(pixels.get_pixel(x, y).0, [0, 0, 0, alpha]);
            }
        }
        assert_eq!(bench.layer("ink").bitmap.as_ref().unwrap().size(), (7, 8));
        assert!(bench.stubs().is_empty());
    }

    #[test]
    fn blur5_moves_each_endpoint_into_the_source() {
        for version in [481, 555] {
            for (fields, size) in [
                (&[("X", 100)][..], (1, 5)),
                (&[("X2", -5)], (1, 5)),
                (&[("X", -3), ("X2", 100)], (7, 5)),
                (&[("Y", 5)], (7, 1)),
                (&[("Y2", i64::from(i32::MIN))], (7, 1)),
                (&[("X", (1 << 32) + 2), ("Y2", 3)], (5, 4)),
            ] {
                let mut bench = Bench::new(version);
                bench.graphics.blur_variant = Some(Some(BlurVariant::ColouredBox));
                bench.layer("ink").bitmap = Some(Bitmap::solid(7, 5, [9; 4]).unwrap());
                let numbers = [&[("BLUR5", 1), ("SET", 1)], fields].concat();
                bench.run(b"CGACT", &[("ID", "ink")], &numbers).unwrap();
                let bitmap = bench.layer("ink").bitmap.as_ref().unwrap();
                assert_eq!(bitmap.size(), size, "{version} {fields:?}");
            }
        }
    }

    #[test]
    fn blur5_selects_the_native_worker_and_tint() {
        for (version, variant, pixel) in [
            (481, BlurVariant::ColouredBox, [19, 33, 67, 28]),
            (481, BlurVariant::BlackBox, [0, 0, 0, 28]),
            (555, BlurVariant::ColouredBox, [19, 33, 67, 28]),
            (555, BlurVariant::Weighted, [0, 0, 0, 63]),
        ] {
            let mut bench = Bench::new(version);
            bench.graphics.blur_variant = Some(Some(variant));
            let mut pixels = yuris_host::surface(5, 5, [9, 19, 29, 0]).unwrap();
            pixels.put_pixel(2, 2, yuris_host::Pixel([9, 8, 7, 255]));
            bench.layer("ink").bitmap = Some(pixels.into());
            bench
                .run(
                    b"CGACT",
                    &[("ID", "ink")],
                    &[("BLUR5", 0), ("SET2", 0x132143)],
                )
                .unwrap();
            let pixels = bench
                .layer("ink")
                .bitmap
                .as_mut()
                .unwrap()
                .pixels_mut()
                .unwrap();
            assert_eq!(pixels.get_pixel(2, 2).0, pixel, "{version} {variant:?}");
            assert!(bench.stubs().is_empty());
        }
    }

    #[cfg(windows)]
    #[test]
    fn an_unidentified_555_engine_draws_the_nine_point_outline_and_reports_it() {
        let draw = |profile, set| {
            let mut bench = Bench::new(555);
            bench.graphics.text_cross = Some(profile);
            bench.layer("ink").bitmap = Some(Bitmap::solid(48, 40, [0; 4]).unwrap());
            bench.run(b"FONT", &[], &[("DRAWMODE", 1)]).unwrap();
            bench
                .run(
                    b"CGACT",
                    &[("ID", "ink"), ("SETSTR", "A")],
                    &[("TEXT", 1), ("SET", set), ("X", 8), ("Y", 8)],
                )
                .unwrap();
            let stubs: Vec<_> = bench.stubs().into_iter().map(str::to_owned).collect();
            let bitmap = bench.layer("ink").bitmap.as_mut().unwrap();
            (bitmap.pixels_mut().unwrap().clone(), stubs)
        };
        let stub = ["CGACT TEXT outline guessed for an unidentified 555 engine"];
        for (set, guessed) in [(0, false), (1, true), (10, true), (-1, true), (11, false)] {
            let (pixels, stubs) = draw(None, set);
            assert!(pixels == draw(Some(false), set).0, "{set}");
            assert_eq!(stubs, &stub[..usize::from(guessed)], "{set}");
        }
        assert!(draw(None, 1).0 != draw(Some(true), 1).0);
        assert!(draw(Some(true), 1).1.is_empty());
    }

    #[test]
    fn only_247_text_opens_a_transparent_alpha_plane_and_does_so_once() {
        for version in [247, 290, 481, 500, 555] {
            let mut bench = Bench::new(version);
            bench.layer("ink").bitmap = Some(Bitmap::solid(3, 2, [10, 20, 30, 255]).unwrap());
            let alpha = |bench: &mut Bench, text: &[(&str, &str)]| {
                let names = [&[("ID", "ink")], text].concat();
                bench.run(b"CGACT", &names, &[("TEXT", 1)]).unwrap();
                let bitmap = bench.layer("ink").bitmap.as_mut().unwrap();
                (
                    bitmap.has_alpha(),
                    bitmap.pixels_mut().unwrap().get_pixel(1, 1).0,
                )
            };
            let opened = if version == 247 { 0 } else { 255 };
            for _ in 0..2 {
                assert_eq!(
                    alpha(&mut bench, &[("SETSTR", "")]),
                    (version == 247, [10, 20, 30, opened]),
                    "{version}"
                );
            }
            if version == 247 {
                let bitmap = bench.layer("ink").bitmap.as_mut().unwrap();
                for pixel in bitmap.pixels_mut().unwrap().pixels_mut() {
                    pixel[3] = 255;
                }
                assert_eq!(
                    alpha(&mut bench, &[("SETSTR", "")]),
                    (true, [10, 20, 30, 255])
                );
            }
        }
    }

    #[test]
    fn only_247_masks_by_bytes() {
        for version in [247, 290, 481, 500, 555] {
            let scene = &Bench::new(version).graphics.scene;
            assert_eq!(scene.byte_masks, version == 247, "{version}");
        }
    }

    #[test]
    fn canvas_commands_change_the_main_size_and_copies_use_their_own_window() {
        let mut bench = Bench::new(555);
        bench.run(b"SYSTEM", &[], &[("SX", 80)]).unwrap();
        assert_eq!(bench.graphics.size, (80, 48));
        bench.run(b"WINDOW", &[], &[("SY", 60)]).unwrap();
        assert_eq!(bench.graphics.size, (80, 60));
        bench
            .run(b"WINDOW", &[("CAPTION", "b")], &[("NO", 1), ("SX", 30)])
            .unwrap();
        assert_eq!(bench.graphics.size, (80, 60));

        // The text mode reads the size without a renderer in between.
        let canvas = |name: &'static [u8], window| {
            let operands = [("NO", window), ("SX", 30)]
                .map(|(key, value)| {
                    VisualOperand::new(key.as_bytes(), VisualResult::Integer(value))
                })
                .into();
            main_canvas(&VisualCommand { name, operands }, (80, 60)).unwrap()
        };
        assert_eq!(canvas(b"WINDOW", 0), (30, 60));
        assert_eq!(canvas(b"WINDOW", 1), (80, 60));
        assert_eq!(canvas(b"TEXT", 0), (80, 60));

        bench
            .graphics
            .secondary
            .insert(":/w1/".to_owned(), (30, 20));
        for (source, size) in [("set/", (80, 60)), (":/w1/set/", (30, 20))] {
            bench.layer(source);
            bench.layer(&format!("{source}image")).bitmap =
                Some(Bitmap::solid(1, 1, [9; 4]).unwrap());
            let names = [("ID", source), ("ID2", "copy")];
            bench.run(b"CGACT", &names, &[("COPY", 1)]).unwrap();
            let copy = bench.layer("copy").bitmap.as_ref().unwrap();
            assert_eq!(copy.size(), size);
        }
    }

    #[test]
    fn a_247_mask_draws_divide_with_the_native_row() {
        let mut bench = Bench::new(247);
        bench.put("base", 0, [41, 143, 179, 255]);
        bench.put("image", 0, [201, 43, 137, 255]);
        bench.put("mask", 0, [3, 240, 155, 255]);
        bench.cg(&[("ID", "mask")], &[("E", 0)]).unwrap();
        bench
            .cg(
                &[("ID", "image"), ("TID", "mask")],
                &[("Z", 1), ("T", 118), ("TA", 15), ("MODE", 4), ("A", 173)],
            )
            .unwrap();
        assert_eq!(
            bench.graphics.draw().unwrap().get_pixel(0, 0).0,
            [145, 109, 186, 255]
        );
        assert!(bench.stubs().is_empty());
    }
}
