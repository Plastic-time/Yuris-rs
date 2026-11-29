use std::collections::{BTreeMap, HashMap};
use std::io;

use encoding_rs::SHIFT_JIS;
use yuris_core::vm::{Site, VisualCommand};
use yuris_host::{
    Bitmap, BitmapFade, Blend, Blur5, Layer, Pixels, Rect, ResizeAxes, ResizePass, Scene, Stacking,
    dimensions,
};

use super::Assets;
use crate::run::product::{self, BlurVariant};
use crate::run::text_font::FontState;

const FIXED_RESIZE: [&[u8]; 6] = [b"FX", b"FX2", b"FSX", b"FY", b"FY2", b"FSY"];

const CACHE_BYTES: usize = 48 * 1024 * 1024;
const SCENE_BYTES: usize = 768 * 1024 * 1024;

pub(in crate::run) struct Graphics {
    pub scene: Scene,
    pub size: (i64, i64),
    /// Canvases of the other windows, by the layer set each one shows.
    pub secondary: BTreeMap<String, (i64, i64)>,
    root: String,
    pub fonts: FontState,
    pub stubs: BTreeMap<String, (Site, usize)>,
    cache: HashMap<Vec<u8>, Option<Bitmap>>,
    cache_bytes: usize,
    pub version: u32,
    blur_variant: Option<Option<BlurVariant>>,
    text_cross: Option<Option<bool>>,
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
            cache: HashMap::new(),
            cache_bytes: 0,
            stubs: BTreeMap::new(),
            version: 0,
            blur_variant: None,
            text_cross: None,
        })
    }

    pub fn draw(&self) -> io::Result<Pixels> {
        self.scene.frame(&self.root, self.size, [0, 0, 0, 255])
    }

    pub fn script_version(&mut self, version: u32) {
        self.version = version;
        self.fonts.script_version(version);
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
        let Some(layer) = self.scene.get(id, alias.unwrap_or_default()) else {
            return Ok(0);
        };
        let size = layer
            .bitmap
            .as_ref()
            .map_or_else(|| self.canvas(id), Bitmap::size);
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
        let mut used: &[&[u8]] = &[];
        match cmd.name {
            b"CG" => {
                self.change(site, cmd, assets)?;
                used = &[
                    b"ID", b"NO", b"IDNO", b"FILE", b"X", b"Y", b"Z", b"A", b"E", b"SX", b"SY",
                    b"MODE", b"LINT", b"LINT2", b"MID", b"TID", b"TIDNO", b"TNO", b"T", b"TA",
                    b"TEX", b"FID", b"F",
                ];
            }
            b"CGEND" => {
                let id = command_id(cmd)?;
                let (key, number) = self.layer_key(&id, number(cmd));
                self.scene.remove(key, number);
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
            // The built-in text window is not drawn. Scripts draw dialogue
            // with CGACT TEXT, so every TEXT operand is listed.
            b"TEXT" => {}
            _ => (),
        }
        self.unused(site, cmd, used);
        Ok(())
    }

    pub fn unused(&mut self, site: Site, cmd: &VisualCommand<'_>, used: &[&[u8]]) {
        for item in &cmd.operands {
            if !used.contains(&item.name) {
                self.stub(
                    site,
                    format!("{} {}", cmd.name.escape_ascii(), item.name.escape_ascii()),
                );
            }
        }
    }

    fn find_image(&mut self, site: Site, asset: &[u8], assets: &mut Assets) -> io::Result<Bitmap> {
        if asset.is_empty() {
            return Bitmap::solid(1, 1, [0, 0, 0, 255]);
        }
        if let Some(cached) = self.cache.get(asset) {
            return cached
                .clone()
                .map_or_else(|| Bitmap::solid(1, 1, [0; 4]), Ok);
        }
        let bitmap = match assets.image(asset) {
            Ok(bitmap) => Some(bitmap),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.stub(site, "CG FILE absent");
                None
            }
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("image {:?}: {error}", decode_text(asset)?),
                ));
            }
        };
        if let Some(bitmap) = &bitmap {
            let (width, height) = bitmap.size();
            let bytes = (width * height * 4) as usize;
            if self.cache_bytes + bytes > CACHE_BYTES || self.cache.len() >= 512 {
                self.cache.clear();
                self.cache_bytes = 0;
            }
            self.cache_bytes += bytes;
        }
        self.cache.insert(asset.to_vec(), bitmap.clone());
        bitmap.map_or_else(|| Bitmap::solid(1, 1, [0; 4]), Ok)
    }

    fn budget(&self) -> io::Result<()> {
        if self.scene.bitmap_bytes() > SCENE_BYTES {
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
        let (name, number) = self.layer_key(&name, number(cmd));
        let number = number.unwrap_or_default();
        let file = if cmd.operand(b"FILE").is_some() {
            Some(raw(cmd, b"FILE").ok_or_else(|| invalid("CG FILE needs a string"))?)
        } else {
            None
        };
        let clip = [b"SX".as_slice(), b"SY"].map(|key| int(cmd, key));
        let bitmap = match (file, clip) {
            // A sized empty file allocates a writable black bitmap.
            (Some(b""), [Some(width), Some(height)]) if !name.ends_with('/') => {
                Some(Bitmap::solid(width, height, [0, 0, 0, 255])?)
            }
            (Some(asset), clip) => {
                if clip.iter().any(Option::is_some) && !name.ends_with('/') {
                    self.stub(site, "CG FILE with SX or SY");
                }
                Some(self.find_image(site, asset, assets)?)
            }
            _ => None,
        };
        let mask = if let Some(raw_id) = raw(cmd, b"MID").filter(|id| !id.is_empty()) {
            // 247 keeps the mask as a separate plane. 290 and 500 are unread.
            if !matches!(self.version, 481 | 555) {
                self.stub(site, "CG MID");
                None
            } else {
                let name = id(raw_id)?;
                let (key, alias) = self.layer_key(&name, None);
                self.scene
                    .get(key, alias.unwrap_or_default())
                    .and_then(|layer| layer.bitmap.clone())
            }
        } else {
            None
        };
        let transition_id = raw(cmd, b"TID").map(id).transpose()?.map(|name| {
            let (key, slot) =
                self.layer_key(&name, int(cmd, b"TIDNO").or_else(|| int(cmd, b"TNO")));
            (!key.is_empty()).then(|| (key.to_owned(), slot.unwrap_or_default()))
        });
        if matches!(&transition_id, Some(Some((key, _))) if key.ends_with('/')) {
            self.stub(site, "CG TID naming a layer set");
        }
        let texture_target = raw(cmd, b"FID").map(id).transpose()?.map(|name| {
            let (key, slot) = self.layer_key(&name, None);
            (!key.is_empty()).then(|| (key.to_owned(), slot.unwrap_or_default()))
        });
        let texture = int(cmd, b"TEX").unwrap_or_default();
        if !matches!(self.version, 481 | 555) {
            for (ignored, name) in [
                (texture == 1, "CG TEX"),
                (texture_target.is_some(), "CG FID"),
                (int(cmd, b"F").is_some_and(|value| value != 0), "CG F"),
            ] {
                if ignored {
                    self.stub(site, name);
                }
            }
        }
        let mode = int(cmd, b"MODE").and_then(Blend::from_mode);
        if int(cmd, b"MODE").is_some() && mode.is_none() {
            self.stub(site, "CG MODE outside supported blend modes");
        }
        let create =
            file.is_some() || name.ends_with('/') && clip.into_iter().any(|part| part.is_some());
        let mut restack = false;
        let same_z_restacks = self.scene.stacking == Stacking::NewestAbove;
        if let Some(layer) = self.scene.get_mut(name, number, create)? {
            if let Some(bitmap) = bitmap {
                layer.bitmap = Some(bitmap);
            }
            if let (Some(bitmap), Some(mask)) = (&mut layer.bitmap, mask.as_ref()) {
                bitmap.replace_alpha(mask)?;
            }
            if let Some(key) = transition_id {
                layer.transition.mask = key;
            }
            layer.transition.progress =
                update(cmd, b"T", i64::from(layer.transition.progress))?.clamp(0, 256) as u16;
            if let Some(precision) = int(cmd, b"TA") {
                layer.transition.precision = precision as i16;
            }
            if matches!(self.version, 481 | 555) {
                layer.transition.texture.enabled |= texture == 1;
                if let Some(target) = texture_target {
                    layer.transition.texture.target = target;
                }
                layer.transition.texture.progress =
                    update(cmd, b"F", i64::from(layer.transition.texture.progress))?.clamp(0, 256)
                        as u16;
            }
            layer.position.0 = update(cmd, b"X", layer.position.0)?;
            layer.position.1 = update(cmd, b"Y", layer.position.1)?;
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
            if name.ends_with('/') {
                layer.clip.0 = clip[0].or(layer.clip.0);
                layer.clip.1 = clip[1].or(layer.clip.1);
            }
        }
        if self.version == 247
            && self
                .scene
                .get(name, number)
                .is_some_and(|layer| uncovered_byte_mask(layer, name.ends_with('/')))
        {
            self.stub(
                site,
                "CG TID on a transparent, blended or grouped 247 layer",
            );
        }
        if restack {
            self.scene.restack(name, number);
        }
        if file.is_some() || mask.is_some() {
            self.budget()?;
        }
        Ok(())
    }

    fn fade_bitmaps(&mut self, site: Site, cmd: &VisualCommand<'_>, op: &[u8]) -> io::Result<()> {
        let named = |field: &[u8], number: Option<i64>| {
            let name = id(raw(cmd, field).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("CGACT {} needs {}", op.escape_ascii(), field.escape_ascii()),
                )
            })?)?;
            let (key, alias) = self.layer_key(&name, number);
            Ok::<_, io::Error>((key.to_owned(), alias.unwrap_or_default()))
        };
        let first = named(b"ID", number(cmd))?;
        let second = named(b"ID2", int(cmd, b"IDNO2").or_else(|| int(cmd, b"NO2")))?;
        let third = named(b"ID3", int(cmd, b"IDNO3").or_else(|| int(cmd, b"NO3")))?;
        let masked = op == b"TRANSITION2";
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

    fn act(&mut self, site: Site, cmd: &VisualCommand<'_>, assets: &Assets) -> io::Result<()> {
        for op in [b"TRANSITION".as_slice(), b"TRANSITION2"] {
            match int(cmd, op) {
                None => {}
                Some(0 | 1) => return self.fade_bitmaps(site, cmd, op),
                Some(value) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("CGACT {} expects 0 or 1 (got {value})", op.escape_ascii()),
                    ));
                }
            }
        }
        let src_id = command_id(cmd)?;
        let (src_id, src_number) = self.layer_key(&src_id, number(cmd));
        let src_number = src_number.unwrap_or_default();
        let dst_id = raw(cmd, b"ID2").map(id).transpose()?;
        let dst_number = int(cmd, b"IDNO2")
            .or_else(|| int(cmd, b"NO2"))
            .unwrap_or(if dst_id.is_some() { 0 } else { src_number });
        let dst_id = dst_id.as_deref().unwrap_or(src_id);
        let ops: &[&[u8]] = &[
            b"COPY",
            b"COPY2",
            b"SWAP",
            b"SWAP2",
            b"SIZE",
            b"SIZE2",
            b"SIZE3",
            b"SIZE4",
            b"SIZE5",
            b"RESIZE",
            b"RECTPAINT",
            b"RECTPAINT2",
            b"RECTPAINT3",
            b"REVERSE",
            b"MERGE",
            b"MERGE2",
            b"TEXT",
        ];
        let blur = int(cmd, b"BLUR5").filter(|_| matches!(self.version, 481 | 555));
        if blur.is_some_and(|value| !matches!(value, 0 | 1)) {
            return Err(invalid("CGACT BLUR5 expects 0 or 1"));
        }
        let Some(op) = ops
            .iter()
            .copied()
            .find(|&op| {
                if op == b"TEXT" {
                    cmd.operand(op).is_some()
                } else {
                    int(cmd, op).is_some_and(|value| value != 0)
                }
            })
            .or_else(|| blur.map(|_| b"BLUR5".as_slice()))
        else {
            self.unused(
                site,
                cmd,
                &[b"ID", b"ID2", b"NO", b"NO2", b"IDNO", b"IDNO2"],
            );
            return Ok(());
        };
        let mut used: Vec<&[u8]> = vec![op, b"ID", b"ID2", b"NO", b"NO2", b"IDNO", b"IDNO2"];
        if op == b"TEXT" {
            return self.draw_text(site, cmd, assets, src_id, src_number, used);
        }
        let Some(source) = self.scene.get(src_id, src_number).cloned() else {
            self.stub(site, "CGACT absent source layer");
            return Ok(());
        };
        let destination = self.scene.get(dst_id, dst_number).cloned();
        if matches!(op, b"SWAP" | b"SWAP2") {
            if let Some(mut destination) = destination {
                let mut source = source;
                if op == b"SWAP2" {
                    std::mem::swap(&mut source.bitmap, &mut destination.bitmap);
                    self.scene.put(src_id, src_number, source)?;
                    self.scene.put(dst_id, dst_number, destination)?;
                } else {
                    self.scene.put(src_id, src_number, destination)?;
                    self.scene.put(dst_id, dst_number, source)?;
                }
            }
            self.unused(site, cmd, &used);
            return Ok(());
        }
        let mut bitmap = if let Some(bitmap) = source.bitmap.clone() {
            bitmap
        } else if src_id.ends_with('/') && matches!(op, b"COPY" | b"COPY2") {
            let canvas = self.canvas(src_id);
            let size = (
                source.clip.0.unwrap_or(canvas.0),
                source.clip.1.unwrap_or(canvas.1),
            );
            self.scene.copy_group(src_id, size, canvas)?.into()
        } else {
            self.stub(site, "CGACT source has no pixels");
            return Ok(());
        };
        let mut result = if op == b"COPY" {
            source.clone()
        } else {
            destination.unwrap_or_default()
        };
        let (w, h) = bitmap.size();
        let param = |name| int(cmd, name).unwrap_or_default();
        let region = |default_w, default_h| Rect {
            left: param(b"X"),
            top: param(b"Y"),
            right: int(cmd, b"X2").unwrap_or(default_w),
            bottom: int(cmd, b"Y2").unwrap_or(default_h),
        };
        match op {
            b"COPY" | b"COPY2" => {
                used.extend([b"X".as_slice(), b"Y", b"X2", b"Y2"]);
                let area = region(w, h);
                if area.left < area.right && area.top < area.bottom {
                    bitmap = bitmap.cropped(area)?;
                } else {
                    self.stub(site, "CGACT empty copy area");
                }
            }
            b"SIZE2"
                if param(b"SIZE2") == 1
                    && matches!(self.version, 481 | 555)
                    && FIXED_RESIZE.iter().any(|&name| cmd.operand(name).is_some()) =>
            {
                used.extend([b"SX".as_slice(), b"SY", b"X", b"Y", b"X2", b"Y2"]);
                used.extend(FIXED_RESIZE);
                let axis = |index: usize, regular: [&[u8]; 3], defaults: [i64; 3]| {
                    std::array::from_fn(|field| {
                        int(cmd, FIXED_RESIZE[index + field]).map_or_else(
                            || {
                                (int(cmd, regular[field]).unwrap_or(defaults[field]) as i32)
                                    .wrapping_mul(100)
                            },
                            |value| value as i32,
                        )
                    })
                };
                let axes = ResizeAxes {
                    x: axis(0, [b"X", b"X2", b"SX"], [0, w - 1, 0]),
                    y: axis(3, [b"Y", b"Y2", b"SY"], [0, h - 1, 0]),
                };
                bitmap = bitmap.resized_fixed(axes, ResizePass::for_host())?;
            }
            b"SIZE" | b"SIZE2" | b"SIZE3" | b"SIZE4" | b"SIZE5" => {
                used.extend([b"SX".as_slice(), b"SY", b"X", b"Y", b"X2", b"Y2"]);
                let area = region(w, h);
                let width = int(cmd, b"SX").unwrap_or(w);
                let height = int(cmd, b"SY").unwrap_or(h);
                if width <= 0 || height <= 0 || area.left >= area.right || area.top >= area.bottom {
                    self.stub(site, "CGACT empty resize area");
                    return Ok(());
                }
                if matches!(op, b"SIZE3" | b"SIZE4" | b"SIZE5") {
                    self.stub(site, format!("CGACT {} filter", op.escape_ascii()));
                }
                bitmap = bitmap
                    .cropped(area)?
                    .resized(width, height, op != b"SIZE")?;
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
                bitmap = bitmap.cropped(area)?;
            }
            b"RECTPAINT" | b"RECTPAINT2" | b"RECTPAINT3" | b"REVERSE" => {
                used.extend([b"SET".as_slice(), b"X", b"Y", b"X2", b"Y2"]);
                let area = region(w, h).intersect(Rect::new(0, 0, w, h));
                let set = param(b"SET");
                let [r, g, b] = rgb(set);
                let rgba = [r, g, b, (set >> 24) as u8];
                let change = |old: &mut [u8; 4]| match op {
                    b"RECTPAINT" => old[..3].copy_from_slice(&rgba[..3]),
                    b"RECTPAINT2" => old[3] = set as u8,
                    b"RECTPAINT3" => *old = rgba,
                    _ => old[..3].iter_mut().for_each(|c| *c = 255 - *c),
                };
                let whole = (area.left, area.top, area.right, area.bottom) == (0, 0, w, h);
                if whole && op == b"RECTPAINT3" {
                    bitmap = Bitmap::solid(w, h, rgba)?;
                } else if let Bitmap::Solid { color, .. } = &mut bitmap
                    && whole
                {
                    change(color);
                } else if area.left < area.right && area.top < area.bottom {
                    let pixels = bitmap.pixels_mut()?;
                    for y in area.top..area.bottom {
                        for x in area.left..area.right {
                            change(&mut pixels.get_pixel_mut(x as u32, y as u32).0);
                        }
                    }
                }
            }
            b"MERGE" | b"MERGE2" => {
                used.extend([b"X".as_slice(), b"Y"]);
                if let Some(base) = result.bitmap.take() {
                    let (bw, bh) = base.size();
                    let mut out = yuris_host::surface(bw, bh, [0; 4])?;
                    let clip = Rect::image(&out);
                    base.draw(
                        &mut out,
                        (0, 0),
                        clip,
                        if op == b"MERGE2" { result.opacity } else { 256 },
                        Blend::Normal,
                    );
                    bitmap.draw(
                        &mut out,
                        (param(b"X"), param(b"Y")),
                        clip,
                        source.opacity,
                        source.blend,
                    );
                    bitmap = out.into();
                    if op == b"MERGE2" {
                        result.opacity = 256;
                    }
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
                    let variant = product::blur(assets.root(), self.version)?;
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
                // Each endpoint is moved into the source on its own.
                let endpoint = |name, default: i64, length: i64| {
                    let value = int(cmd, name).map_or(default, |value| i64::from(value as i32));
                    value.min(length - 1).max(0)
                };
                let area = Rect {
                    left: endpoint(b"X", 0, w),
                    top: endpoint(b"Y", 0, h),
                    right: endpoint(b"X2", w - 1, w) + 1,
                    bottom: endpoint(b"Y2", h - 1, h) + 1,
                };
                bitmap = bitmap.blur5(area, radius, kernel)?;
            }
            _ => (),
        }
        result.bitmap = Some(bitmap);
        self.scene.put(dst_id, dst_number, result)?;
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
        let empty = raw(cmd, b"SETSTR")
            .and_then(|text| text.first())
            .is_none_or(|&byte| byte == 0);
        if empty && self.version != 247 {
            return Ok(());
        }
        let Some(layer) = self.scene.get_mut(id, number, false)? else {
            self.stub(site, "CGACT absent source layer");
            return Ok(());
        };
        let Some(bitmap) = &mut layer.bitmap else {
            self.stub(site, "CGACT source has no pixels");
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
                    let profile = product::text_cross(assets.root())?;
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

    pub fn layer_key<'a>(&self, name: &'a str, number: Option<i64>) -> (&'a str, Option<i64>) {
        // Legacy E-ris fades refer to numbered CG layers using e.g. CG.1.
        if number.is_none()
            && matches!(self.version, 247 | 290)
            && self.scene.get(name, 0).is_none()
            && let Some((base, suffix)) = name.rsplit_once('.')
            && let Ok(slot) = suffix.parse()
            && self.scene.get(base, slot).is_some()
        {
            return (base, Some(slot));
        }
        (name, number)
    }
}

pub(in crate::run) fn decode_text(bytes: &[u8]) -> io::Result<std::borrow::Cow<'_, str>> {
    SHIFT_JIS
        .decode_without_bom_handling_and_without_replacement(bytes)
        .ok_or_else(|| invalid("invalid Shift-JIS in graphics operand"))
}

pub(in crate::run) fn id(raw: &[u8]) -> io::Result<String> {
    let decoded = decode_text(raw)?.replace('\\', "/").to_ascii_lowercase();
    Ok(decoded.strip_prefix(":/w0/").unwrap_or(&decoded).to_owned())
}

// 247 draws these with row routines of their own. The host uses the later
// versions' rules for them.
fn uncovered_byte_mask(layer: &Layer, group: bool) -> bool {
    layer.transition.mask.is_some()
        && (1..256).contains(&layer.transition.progress)
        && (group
            || layer.blend != Blend::Normal
            || layer.bitmap.as_ref().is_some_and(Bitmap::has_alpha))
}

pub(in crate::run) fn command_id(cmd: &VisualCommand<'_>) -> io::Result<String> {
    id(raw(cmd, b"ID").ok_or_else(|| invalid("graphics operation requires ID"))?)
}

pub(in crate::run) fn number(cmd: &VisualCommand<'_>) -> Option<i64> {
    int(cmd, b"IDNO").or_else(|| int(cmd, b"NO"))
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

fn rgb(color: i64) -> [u8; 3] {
    [(color >> 16) as u8, (color >> 8) as u8, color as u8]
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yuris_core::vm::{VisualOperand, VisualResult};

    const SITE: Site = Site {
        script: 0,
        offset: 0,
        line: 0,
        opcode: 0,
    };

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
    fn only_size2_one_takes_the_fixed_path() {
        for (mode, size) in [(1, (3, 1)), (2, (4, 2)), (-1, (4, 2))] {
            let mut bench = Bench::new(481);
            bench.layer("crop").bitmap = Some(Bitmap::solid(5, 3, [9; 4]).unwrap());
            bench
                .run(
                    b"CGACT",
                    &[("ID", "crop")],
                    &[
                        ("SIZE2", mode),
                        ("FSX", 301),
                        ("FSY", 100),
                        ("SX", 4),
                        ("SY", 2),
                    ],
                )
                .unwrap();
            let bitmap = bench.layer("crop").bitmap.as_ref().unwrap();
            assert_eq!(bitmap.size(), size, "{mode}");
            let stubs = bench.stubs();
            assert_eq!(stubs.contains(&"CGACT FSX"), mode != 1, "{mode} {stubs:?}");
        }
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
    fn a_mask_copy_is_left_to_the_versions_whose_rules_are_known() {
        for (version, alpha, size, stubs) in [
            (247, 255, 1, &["CG MID"][..]),
            (290, 255, 1, &["CG MID"]),
            (500, 255, 1, &["CG MID"]),
            (481, 90, 1, &[]),
            (555, 90, 1, &[]),
            (247, 255, 2, &["CG MID"]),
            (500, 255, 2, &["CG MID"]),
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
            assert_eq!(bench.stubs(), stubs, "{version}");
            // An empty name binds nothing in any version.
            let mut bench = Bench::new(version);
            bench.layer("a").bitmap = Some(Bitmap::solid(1, 1, [1, 2, 3, 255]).unwrap());
            bench.cg(&[("ID", "a"), ("MID", "")], &[]).unwrap();
            assert!(bench.stubs().is_empty(), "{version}");
        }
        let mut bench = Bench::new(481);
        bench.layer("mask").bitmap = Some(Bitmap::solid(2, 1, [0; 4]).unwrap());
        bench.layer("a").bitmap = Some(Bitmap::solid(1, 1, [0; 4]).unwrap());
        assert!(bench.cg(&[("ID", "a"), ("MID", "mask")], &[]).is_err());
    }

    #[test]
    fn a_layer_set_used_as_a_transition_mask_is_reported() {
        for (mask, stubs) in [
            ("set/", &["CG TID naming a layer set"][..]),
            ("set", &[]),
            ("", &[]),
        ] {
            let mut bench = Bench::new(481);
            bench.layer("a");
            bench.cg(&[("ID", "a"), ("TID", mask)], &[]).unwrap();
            assert_eq!(bench.stubs(), stubs, "{mask:?}");
        }
    }

    #[test]
    fn a_size_next_to_an_image_file_is_reported() {
        let stub = &["CG FILE with SX or SY"][..];
        for (file, size, stubs) in [
            ("a.png", &[("SX", 1), ("SY", 1)][..], stub),
            ("a.png", &[("SX", 1)], stub),
            ("", &[("SY", 1)], stub),
            ("", &[("SX", 2), ("SY", 2)], &[]),
            ("", &[], &[]),
        ] {
            let mut bench = Bench::new(481);
            let image = Bitmap::solid(3, 3, [1, 2, 3, 255]).unwrap();
            bench.graphics.cache.insert(b"a.png".to_vec(), Some(image));
            bench.cg(&[("ID", "a"), ("FILE", file)], size).unwrap();
            assert_eq!(bench.stubs(), stubs, "{file:?} {size:?}");
        }
        // A layer set takes the size as its clip.
        let mut bench = Bench::new(481);
        bench
            .cg(&[("ID", "a/"), ("FILE", "")], &[("SX", 1)])
            .unwrap();
        assert!(bench.stubs().is_empty());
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
            bench.put("a", 0, [0; 4]);
            let set = |bench: &mut Bench, text: &[(&str, &str)], numbers: &[(&str, i64)]| {
                let text = [&[("ID", "a")], text].concat();
                bench.cg(&text, numbers).unwrap();
                bench.layer("a").transition.clone()
            };
            let key = |name: &str, number| Some((name.to_owned(), number));
            let tid = [("TID", "M")];
            assert_eq!(set(&mut bench, &tid, &[]).mask, key("m", 0));
            assert_eq!(set(&mut bench, &tid, &[("TNO", 3)]).mask, key("m", 3));
            let both = [("TNO", 3), ("TIDNO", 2)];
            assert_eq!(set(&mut bench, &tid, &both).mask, key("m", 2));
            assert_eq!(set(&mut bench, &[], &[("T", 7)]).mask, key("m", 2));
            assert_eq!(set(&mut bench, &[("TID", "")], &[]).mask, None);
            for (given, stored) in [(300, 256), (-1, 0), (100, 100)] {
                assert_eq!(set(&mut bench, &[], &[("T", given)]).progress, stored);
            }
            assert_eq!(set(&mut bench, &[], &[("TA", 64)]).precision, 64);

            let textured = matches!(version, 481 | 555);
            let only = |value| if textured { value } else { None };
            let fade = set(&mut bench, &[("FID", "N")], &[("TEX", 1), ("F", 300)]).texture;
            assert_eq!(fade.enabled, textured);
            assert_eq!(fade.target, only(key("n", 0)));
            assert_eq!(fade.progress, if textured { 256 } else { 0 });
            // TEX=0 leaves a textured layer as it is.
            let fade = set(&mut bench, &[], &[("TEX", 0), ("F", -1)]).texture;
            assert_eq!((fade.enabled, fade.progress), (textured, 0));
            assert_eq!(set(&mut bench, &[("FID", "")], &[]).texture.target, None);
        }
    }

    #[test]
    fn mid_copies_the_mask_at_command_time() {
        for version in [481, 555] {
            let mut bench = Bench::new(version);
            bench.put("m", 0, [10, 20, 90, 255]);
            bench.put("a", 0, [1, 2, 3, 255]);
            bench.cg(&[("ID", "a"), ("MID", "m")], &[]).unwrap();
            bench.put("m", 0, [0; 4]);
            assert_eq!(bench.row("a", 0), [[1, 2, 3, 90]; 2]);
            for missing in ["", "absent"] {
                bench.cg(&[("ID", "a"), ("MID", missing)], &[]).unwrap();
                assert_eq!(bench.row("a", 0), [[1, 2, 3, 90]; 2]);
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
            ("a", 1, 3, "TRANSITION"),
            ("b", 2, 3, "TRANSITION"),
            ("c", 3, 3, "TRANSITION"),
            ("c", 3, 4, "TRANSITION2"),
            ("d", 4, 4, "TRANSITION2"),
        ] {
            let mut bench = fresh();
            bench.graphics.scene.remove(name, Some(number));
            assert!(run(&mut bench, count, &[(op, 1), ("SET", 9)]).is_err());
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
        assert_eq!(pixels.get_pixel(2, 2).0, [0, 0, 0, 28]);
        assert_eq!(pixels.get_pixel(1, 3).0, [0, 0, 0, 28]);
        assert_eq!(pixels.get_pixel(0, 0).0, [0; 4]);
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
            for text in [&[("SETSTR", "")][..], &[]] {
                assert_eq!(
                    alpha(&mut bench, text),
                    (version == 247, [10, 20, 30, opened]),
                    "{version}"
                );
            }
            if version == 247 {
                let bitmap = bench.layer("ink").bitmap.as_mut().unwrap();
                for pixel in bitmap.pixels_mut().unwrap().pixels_mut() {
                    pixel[3] = 255;
                }
                assert_eq!(alpha(&mut bench, &[]), (true, [10, 20, 30, 255]));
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
    fn a_247_mask_on_a_layer_the_byte_rows_do_not_cover_is_reported() {
        let report = |version, alpha, name: &str, mode, t| {
            let mut bench = Bench::new(version);
            bench.layer("mask").bitmap = Some(Bitmap::solid(2, 2, [9; 4]).unwrap());
            bench.layer(name).bitmap = Some(Bitmap::solid(2, 2, [1, 2, 3, alpha]).unwrap());
            let numbers = [("T", t), ("TA", 32), ("MODE", mode)];
            bench
                .cg(&[("ID", name), ("TID", "mask")], &numbers)
                .unwrap();
            bench
                .stubs()
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>()
        };
        let stub = ["CG TID on a transparent, blended or grouped 247 layer"];
        assert!(report(247, 255, "image", 0, 128).is_empty());
        assert_eq!(report(247, 128, "image", 0, 128), stub);
        assert_eq!(report(247, 255, "image", 1, 128), stub);
        assert_eq!(report(247, 255, "set/", 0, 128), stub);
        assert!(report(247, 128, "image", 0, 256).is_empty());
        assert!(report(247, 128, "image", 0, 0).is_empty());
        assert!(report(290, 128, "image", 0, 128).is_empty());
    }
}
