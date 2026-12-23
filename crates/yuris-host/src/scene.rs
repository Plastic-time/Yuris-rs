use std::borrow::{Borrow, Cow};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io;
use std::sync::{Arc, Weak};

use crate::bitmap::extent;
use crate::composite::{
    Registers, blit_four_leaf, blit_native_rows, blit_native_solid, blit_pixels, paint_row,
};
use crate::texture::TextureInput;
use crate::transition::{Transition, draw_texture, draw_transition};
use crate::{
    Blend, Pixel, Pixels, Rect, SoftwareBlend, Texture, TextureDevice, TextureDraw,
    TextureTransform, blit, crop, resize, surface,
};

#[derive(Clone)]
pub enum Bitmap {
    Solid {
        size: (i64, i64),
        color: [u8; 4],
    },
    Image {
        pixels: Arc<Pixels>,
        alpha: Option<bool>,
    },
}

impl Bitmap {
    pub fn solid(width: i64, height: i64, color: [u8; 4]) -> io::Result<Self> {
        extent(width, height)?;
        Ok(Self::Solid {
            size: (width, height),
            color,
        })
    }

    /// The pixels it keeps, which copies of it share.
    fn bytes(&self) -> usize {
        match self {
            Self::Solid { .. } => 0,
            Self::Image { pixels, .. } => pixels.as_raw().len(),
        }
    }

    pub fn size(&self) -> (i64, i64) {
        match self {
            Self::Solid { size, .. } => *size,
            Self::Image { pixels, .. } => (pixels.width().into(), pixels.height().into()),
        }
    }

    pub(crate) fn pixel(&self, (x, y): (i64, i64)) -> Option<[u8; 4]> {
        let (w, h) = self.size();
        if !(0..w).contains(&x) || !(0..h).contains(&y) {
            return None;
        }
        Some(match self {
            Self::Solid { color, .. } => *color,
            Self::Image { pixels, .. } => pixels.get_pixel(x as u32, y as u32).0,
        })
    }

    pub fn has_alpha(&self) -> bool {
        match self {
            Self::Solid { color, .. } => color[3] != 255,
            Self::Image { pixels, alpha } => {
                alpha.unwrap_or_else(|| pixels.pixels().any(|pixel| pixel[3] != 255))
            }
        }
    }

    pub fn mark_alpha(&mut self) {
        if let Self::Image { alpha, .. } = self {
            *alpha = Some(true);
        }
    }

    /// A solid bitmap has no flag of its own, so it keeps its color's.
    pub fn set_alpha(&mut self, flag: bool) {
        if let Self::Image { alpha, .. } = self {
            *alpha = Some(flag);
        }
    }

    /// Keeps the engine's alpha flag independently of the stored fourth byte.
    pub fn with_native_alpha(pixels: Pixels, alpha: bool) -> Self {
        Self::Image {
            pixels: Arc::new(pixels),
            alpha: Some(alpha),
        }
    }

    /// Gives an opaque bitmap a transparent alpha plane.
    pub fn open_alpha(&mut self) -> io::Result<()> {
        if !self.has_alpha() {
            for pixel in self.pixels_mut()?.pixels_mut() {
                pixel[3] = 0;
            }
            self.mark_alpha();
        }
        Ok(())
    }

    pub fn pixels_mut(&mut self) -> io::Result<&mut Pixels> {
        if let Self::Solid {
            size: (width, height),
            color,
        } = self
        {
            *self = surface(*width, *height, *color)?.into();
        }
        match self {
            Self::Image { pixels, .. } => Ok(Arc::make_mut(pixels)),
            Self::Solid { .. } => unreachable!(),
        }
    }

    pub fn resized(&self, width: i64, height: i64, smooth: bool) -> io::Result<Self> {
        if (width, height) == self.size() {
            return Ok(self.clone());
        }
        match self {
            Self::Solid { color, .. } => Self::solid(width, height, *color),
            Self::Image { pixels, alpha } => {
                resize(pixels, width, height, smooth).map(|pixels| Self::Image {
                    pixels: Arc::new(pixels),
                    alpha: *alpha,
                })
            }
        }
    }

    pub fn cropped(&self, rect: Rect) -> io::Result<Self> {
        let (width, height) = self.size();
        let w = rect.right.saturating_sub(rect.left);
        let h = rect.bottom.saturating_sub(rect.top);
        if (rect.left, rect.top, w, h) == (0, 0, width, height) {
            return Ok(self.clone());
        }
        if let Self::Solid { color, .. } = self
            && (color[3] == 0
                || rect.left >= 0 && rect.top >= 0 && rect.right <= width && rect.bottom <= height)
        {
            return Self::solid(w, h, *color);
        }
        match self {
            Self::Image { pixels, alpha } => {
                crop(pixels, rect.left, rect.top, w, h).map(|pixels| Self::Image {
                    pixels: Arc::new(pixels),
                    alpha: if rect.left < 0
                        || rect.top < 0
                        || rect.right > width
                        || rect.bottom > height
                    {
                        Some(true)
                    } else {
                        *alpha
                    },
                })
            }
            Self::Solid { .. } => {
                let mut image = surface(w, h, [0; 4])?;
                let clip = Rect::image(&image);
                self.draw(
                    &mut image,
                    (rect.left.saturating_neg(), rect.top.saturating_neg()),
                    clip,
                    256,
                    Blend::Normal,
                );
                Ok(image.into())
            }
        }
    }

    /// Changes the canvas dimensions and keeps the RGBA bytes in the overlap.
    pub fn on_canvas(&self, rect: Rect, fill: [u8; 4]) -> io::Result<Self> {
        let (w, h) = self.size();
        let bounds = Rect::new(0, 0, w, h);
        if rect.left >= 0 && rect.top >= 0 && rect.right <= w && rect.bottom <= h {
            return self.cropped(rect);
        }
        let width = rect.right.saturating_sub(rect.left);
        let height = rect.bottom.saturating_sub(rect.top);
        if let Self::Solid { color, .. } = self
            && *color == fill
        {
            return Self::solid(width, height, *color);
        }
        let mut out = surface(width, height, fill)?;
        let overlap = rect.intersect(bounds);
        for y in overlap.top..overlap.bottom {
            for x in overlap.left..overlap.right {
                *out.get_pixel_mut((x - rect.left) as u32, (y - rect.top) as u32) =
                    Pixel(self.pixel((x, y)).unwrap());
            }
        }
        Ok(Self::Image {
            pixels: Arc::new(out),
            alpha: Some(self.has_alpha() || fill[3] != 255),
        })
    }

    pub fn draw(
        &self,
        target: &mut Pixels,
        position: (i64, i64),
        clip: Rect,
        opacity: u16,
        blend: Blend,
    ) {
        match self {
            Self::Image { pixels, alpha } => {
                blit_pixels(target, pixels, position, clip, opacity, blend, *alpha);
            }
            Self::Solid { size, color } => {
                if color[3] == 0 || opacity == 0 {
                    return;
                }
                let area = Rect::new(position.0, position.1, size.0, size.1)
                    .intersect(clip)
                    .intersect(Rect::image(target));
                for y in area.top..area.bottom {
                    for x in area.left..area.right {
                        paint_row(
                            target.get_pixel_mut(x as u32, y as u32),
                            Pixel(*color),
                            opacity,
                            blend,
                            color[3] == 255,
                        );
                    }
                }
            }
        }
    }
}

impl From<Pixels> for Bitmap {
    fn from(pixels: Pixels) -> Self {
        Self::Image {
            pixels: Arc::new(pixels),
            alpha: None,
        }
    }
}

/// Four-leaf's display-time inverse RGB mask.
#[derive(Clone)]
pub struct DibMask {
    pub id: Option<(String, i64)>,
    pub enabled: bool,
    pub offset: (i32, i32),
}

impl Default for DibMask {
    fn default() -> Self {
        Self {
            id: None,
            enabled: true,
            offset: (0, 0),
        }
    }
}

#[derive(Clone)]
pub struct Layer {
    pub bitmap: Option<Bitmap>,
    pub ymv: Option<crate::Ymv>,
    pub position: (i64, i64),
    pub clip: (Option<i64>, Option<i64>),
    pub opacity: u16,
    pub transition: Transition,
    pub dib_mask: DibMask,
    pub texture: Option<Texture>,
    pub transform: TextureTransform,
    pub texture_saturation: u16,
    pub texture_modulation: u32,
    pub texture_quality: i8,
    pub remalloc: bool,
    pub visible: bool,
    pub z: i64,
    pub blend: Blend,
    pub texture_mode: Option<i8>,
    pub user_integers: [i64; 2],
    order: u64,
    /// Four-leaf's sibling position after SWAP2 has put raw Z out of order.
    inserted_z: Option<i64>,
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            bitmap: None,
            ymv: None,
            position: (0, 0),
            clip: (None, None),
            opacity: 256,
            transition: Transition::default(),
            dib_mask: DibMask::default(),
            texture: None,
            transform: TextureTransform::default(),
            texture_saturation: 128,
            texture_modulation: 0x80_8080,
            texture_quality: 0,
            remalloc: false,
            visible: true,
            z: 0,
            blend: Blend::Normal,
            texture_mode: None,
            user_integers: [0; 2],
            order: 0,
            inserted_z: None,
        }
    }
}

impl Layer {
    /// Every bitmap the layer holds. Layers can share pixels.
    fn bitmaps(&self) -> impl Iterator<Item = &Bitmap> {
        self.bitmap
            .iter()
            .chain(self.texture.iter().map(Texture::bitmap))
            .chain(self.ymv.iter().filter_map(crate::Ymv::cached_bitmap))
    }

    fn texture_draw(&self, version: u32, origin: (i64, i64), clip: Rect) -> TextureDraw {
        TextureDraw {
            version,
            transform: self.transform,
            origin,
            clip,
            opacity: self.opacity,
            blend: self.blend,
            mode: self.texture_mode,
        }
    }

    pub fn resize_backing(&self, size: (i64, i64), named_destination: bool) -> Option<&Bitmap> {
        self.bitmap.as_ref().filter(|bitmap| {
            let old = bitmap.size();
            named_destination && (size == old || self.remalloc && size.0 < old.0 && size.1 < old.1)
        })
    }

    pub fn set_resized_bitmap(
        &mut self,
        mut bitmap: Bitmap,
        keep_flag: bool,
        named_destination: bool,
    ) -> io::Result<()> {
        let size = bitmap.size();
        let old = self.resize_backing(size, named_destination);
        let shrink = old.is_some_and(|old| size != old.size());
        // These versions copy the flag only when they allocate a new buffer.
        if let Some(old) = old
            && keep_flag
        {
            let flag = old.has_alpha();
            if bitmap.has_alpha() != flag {
                bitmap.pixels_mut()?;
                bitmap.set_alpha(flag);
            }
        }
        if shrink && let Some(Bitmap::Image { pixels, .. }) = self.bitmap.as_ref() {
            let alpha = bitmap.has_alpha();
            let bytes = bitmap.pixels_mut()?.as_raw();
            let width = size.0 as u32;
            let height = size.1 as u32;
            let length = width as usize * height as usize * 4;
            let mut backing = (**pixels).clone().into_raw();
            backing
                .get_mut(..length)
                .ok_or_else(|| io::Error::other("resize backing is too short"))?
                .copy_from_slice(&bytes[..length]);
            let pixels = Pixels::from_raw(width, height, backing)
                .ok_or_else(|| io::Error::other("resize backing is too short"))?;
            self.bitmap = Some(Bitmap::with_native_alpha(pixels, alpha));
        } else {
            self.bitmap = Some(bitmap);
        }
        Ok(())
    }
}

/// Where a layer goes among siblings of equal Z when it is inserted.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Stacking {
    /// After the existing equal-Z layers, so it draws on top.
    #[default]
    NewestAbove,
    /// Before the existing equal-Z layers, so it draws below them.
    NewestBelow,
}

#[derive(Default)]
pub struct Scene {
    layers: BTreeMap<(String, i64), Layer>,
    order: u64,
    texture_device: TextureDevice,
    pub stacking: Stacking,
    pub version: u32,
    /// 247 evaluates masked layers per byte of its 24-bit rows.
    pub byte_masks: bool,
    /// How each layer looked when the scripts last reached it in this frame.
    touched: BTreeMap<(String, i64), Look>,
    /// Layers that changed between two of those visits.
    retouched: BTreeSet<(String, i64)>,
}

impl Scene {
    pub fn layers(&self) -> impl Iterator<Item = (&str, i64, &Layer)> {
        self.layers
            .iter()
            .map(|((name, number), layer)| (name.as_str(), *number, layer))
    }

    pub fn get(&self, name: &str, number: i64) -> Option<&Layer> {
        let (name, number) = borrowed_key(name, number);
        self.layers.get(&(name.as_ref(), number) as &dyn LayerName)
    }

    fn bitmap_at(&self, key: &Option<(String, i64)>) -> Option<&Bitmap> {
        let (name, number) = key.as_ref()?;
        self.get(name, *number)?.bitmap.as_ref()
    }

    fn texture_at(&self, key: &Option<(String, i64)>) -> Option<TextureInput<'_>> {
        let (name, number) = key.as_ref()?;
        Some(
            self.get(name, *number)?
                .texture
                .as_ref()
                .map_or(TextureInput::Unbound, |texture| {
                    TextureInput::Bitmap(texture.bitmap())
                }),
        )
    }

    pub fn get_mut(
        &mut self,
        name: &str,
        number: i64,
        create: bool,
    ) -> io::Result<Option<&mut Layer>> {
        let (base, slot) = borrowed_key(name, number);
        let key = &(base.as_ref(), slot) as &dyn LayerName;
        if self.version != 555 && (!create || self.layers.contains_key(key)) {
            return Ok(self.layers.get_mut(key));
        }
        let key = (base.into_owned(), slot);
        self.get_key_mut(&key, name, create)
    }

    fn get_key_mut(
        &mut self,
        key: &(String, i64),
        name: &str,
        create: bool,
    ) -> io::Result<Option<&mut Layer>> {
        if create && !self.layers.contains_key(key) {
            if self.layers.len() >= 16_384 || name.len() > 4096 || name.matches('/').count() > 32 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "graphics layer limit",
                ));
            }
            self.order = self.order.saturating_add(1);
            self.layers.insert(
                key.clone(),
                Layer {
                    order: self.order,
                    ..Layer::default()
                },
            );
            if self.version == 247 {
                self.place_four_leaf_sibling(key, 0, false);
            }
        }
        if self.version == 555
            && let Some(layer) = self.layers.get(key)
        {
            // 555 marks a layer each time a command changes it (0x410550),
            // so a change undone before the frame ends still redraws it.
            let look = Look::of(layer);
            match self.touched.get_mut(key) {
                Some(seen) if *seen != look => {
                    *seen = look;
                    self.retouched.insert(key.clone());
                }
                Some(_) => {}
                None => {
                    self.touched.insert(key.clone(), look);
                }
            }
        }
        Ok(self.layers.get_mut(key))
    }

    /// Inserts an existing layer again among its equal-Z siblings, as the
    /// engine does when the scripts set its Z.
    pub fn restack(&mut self, name: &str, number: i64) {
        let key = scene_key(name, number);
        if let Some(layer) = self.layers.get_mut(&key) {
            self.order = self.order.saturating_add(1);
            layer.order = self.order;
            let z = layer.z;
            if self.version == 247 {
                self.place_four_leaf_sibling(&key, z, false);
            }
        }
    }

    fn place_four_leaf_sibling(&mut self, key: &(String, i64), z: i64, force: bool) {
        let parent = layer_parent(&key.0);
        let siblings = self
            .layers
            .range((parent.to_owned(), i64::MIN)..)
            .take_while(|((name, _), _)| name.starts_with(parent))
            .filter(|(other, _)| *other != key && layer_parent(&other.0) == parent);
        if !force
            && !siblings
                .clone()
                .any(|(_, layer)| layer.inserted_z.is_some())
        {
            self.layers.get_mut(key).unwrap().inserted_z = None;
            return;
        }
        let mut siblings: Vec<_> = siblings.collect();
        siblings.sort_unstable_by_key(|(_, layer)| {
            (
                layer.inserted_z.unwrap_or(layer.z),
                std::cmp::Reverse(layer.order),
            )
        });
        // 0x41903c scans the linked list from the head and compares raw Z.
        // SWAP2 may have changed those values without moving the nodes.
        let position = siblings
            .iter()
            .position(|(_, layer)| z <= layer.z)
            .unwrap_or(siblings.len());
        let mut order: Vec<_> = siblings.into_iter().map(|(key, _)| key.clone()).collect();
        order.insert(position, key.clone());
        for (index, key) in order.iter().enumerate() {
            self.layers.get_mut(key).unwrap().inserted_z = Some(index as i64);
        }
    }

    /// Renames both nodes and inserts each at the Z of its new name.
    /// SWAP2 also restores selected presentation fields to each name.
    pub fn swap(
        &mut self,
        src: (&str, i64),
        dst: (&str, i64),
        restore_presentation: bool,
        version: u32,
    ) -> io::Result<()> {
        let src_key = scene_key(src.0, src.1);
        let dst_key = scene_key(dst.0, dst.1);
        let invalid_state = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "graphics layer state is inconsistent",
            )
        };
        let Some(mut a) = self.layers.get(&src_key).cloned() else {
            return Ok(());
        };
        let Some(mut b) = self.get_key_mut(&dst_key, dst.0, true)?.cloned() else {
            return Ok(());
        };
        std::mem::swap(&mut a, &mut b);
        std::mem::swap(&mut a.z, &mut b.z);
        std::mem::swap(&mut a.position, &mut b.position);
        let ordered_247 = version == 247 && layer_parent(src.0) == layer_parent(dst.0);
        if ordered_247 && a.z != b.z {
            self.layers.get_mut(&src_key).ok_or_else(invalid_state)?.z = b.z;
            self.place_four_leaf_sibling(&src_key, b.z, true);
            self.layers.get_mut(&dst_key).ok_or_else(invalid_state)?.z = a.z;
            self.place_four_leaf_sibling(&dst_key, a.z, true);
            a.inserted_z = self
                .layers
                .get(&dst_key)
                .ok_or_else(invalid_state)?
                .inserted_z;
            b.inserted_z = self
                .layers
                .get(&src_key)
                .ok_or_else(invalid_state)?
                .inserted_z;
        } else if version != 247 || a.z != b.z {
            b.order = self.order.saturating_add(1);
            a.order = self.order.saturating_add(2);
            self.order = a.order;
            a.inserted_z = None;
            b.inserted_z = None;
        }
        if restore_presentation {
            // 247 0x418e8d, 290 0x41e1e9, 481 0x42ee95,
            // 500 0x42679a and Drapri 0x42bf8d.
            std::mem::swap(&mut a.visible, &mut b.visible);
            std::mem::swap(&mut a.opacity, &mut b.opacity);
            std::mem::swap(&mut a.blend, &mut b.blend);
            std::mem::swap(&mut a.texture_mode, &mut b.texture_mode);
            std::mem::swap(&mut a.transition.progress, &mut b.transition.progress);
            std::mem::swap(&mut a.transition.precision, &mut b.transition.precision);
            if version == 247 {
                std::mem::swap(&mut a.dib_mask.enabled, &mut b.dib_mask.enabled);
                std::mem::swap(&mut a.dib_mask.offset, &mut b.dib_mask.offset);
            }
            if version == 247 && a.z != b.z {
                if !ordered_247 {
                    a.inserted_z = Some(a.z);
                    b.inserted_z = Some(b.z);
                }
                std::mem::swap(&mut a.z, &mut b.z);
            }
        }
        self.layers.insert(src_key, a);
        self.layers.insert(dst_key, b);
        Ok(())
    }

    pub fn put(&mut self, name: &str, number: i64, mut layer: Layer) -> io::Result<()> {
        if let Some(old) = self.get_mut(name, number, true)? {
            layer.order = old.order;
            layer.inserted_z = old.inserted_z;
            *old = layer;
        }
        Ok(())
    }

    /// Lets go of a layer's bitmap, so that a caller who holds the only other
    /// reference can edit the pixels without copying them, and then `put` the
    /// layer back.
    pub fn release_bitmap(&mut self, name: &str, number: i64) {
        let (name, number) = borrowed_key(name, number);
        let key = &(name.as_ref(), number) as &dyn LayerName;
        if let Some(layer) = self.layers.get_mut(key) {
            layer.bitmap = None;
        }
    }

    pub fn remove(&mut self, name: &str, number: Option<i64>) {
        let key = scene_key(name, number.unwrap_or_default());
        if number.is_none() && name.ends_with('/') && self.layers.contains_key(&key) {
            let keys: Vec<_> = self
                .layers
                .range((name.to_owned(), i64::MIN)..)
                .take_while(|((id, _), _)| {
                    id == name || name.ends_with('/') && id.starts_with(name)
                })
                .map(|(key, _)| key.clone())
                .collect();
            for key in keys {
                self.layers.remove(&key);
            }
        } else {
            self.layers.remove(&key);
        }
    }

    /// Whether the backing pixels take more than `limit` bytes. Most calls
    /// need no search for shared copies: counting them twice stays below it.
    pub fn bitmaps_exceed(&self, limit: usize) -> bool {
        let bound = self
            .layers
            .values()
            .map(|layer| {
                let encoded = layer
                    .ymv
                    .as_ref()
                    .map_or(0, |ymv| ymv.encoded_allocation().1);
                encoded + layer.bitmaps().map(Bitmap::bytes).sum::<usize>()
            })
            .fold(0, usize::saturating_add);
        bound > limit && self.bitmap_bytes() > limit
    }

    /// Actual backing pixels. Layers sharing copies are counted once.
    pub fn bitmap_bytes(&self) -> usize {
        let mut seen = HashSet::new();
        let mut sources = HashSet::new();
        let encoded: usize = self
            .layers
            .values()
            .filter_map(|layer| layer.ymv.as_ref())
            .map(crate::Ymv::encoded_allocation)
            .filter_map(|(address, bytes)| sources.insert(address).then_some(bytes))
            .sum();
        encoded
            + self
                .layers
                .values()
                .flat_map(Layer::bitmaps)
                .filter_map(|bitmap| match bitmap {
                    Bitmap::Image { pixels: image, .. } if seen.insert(Arc::as_ptr(image)) => {
                        Some(image.as_raw().len())
                    }
                    _ => None,
                })
                .sum::<usize>()
    }

    /// Reads a layer's own pixel at a canvas point, using the same parent
    /// origins and clipping rectangles as the software compositor.
    pub fn pixel_at(
        &self,
        root: &str,
        name: &str,
        number: i64,
        point: (i64, i64),
    ) -> Option<[u8; 4]> {
        let layer = self.get(name, number)?;
        let relative = name.strip_prefix(root)?.trim_end_matches('/');
        let mut point = point;
        for (end, _) in relative.match_indices('/') {
            let group_id = &name[..root.len() + end + 1];
            if let Some(group) = self.get(group_id, 0) {
                point = local_point(group, point)?;
            }
        }
        layer.bitmap.as_ref()?.pixel(local_point(layer, point)?)
    }

    pub fn frame(&self, group: &str, size: (i64, i64), clear: [u8; 4]) -> io::Result<Pixels> {
        self.compose(group, size, size, clear, false)
    }

    pub fn texture_frame(&self, group: &str, size: (i64, i64)) -> io::Result<Pixels> {
        self.compose(group, size, size, [0; 4], true)
    }

    pub fn copy_texture(&self, layer: &Layer, size: (i64, i64)) -> io::Result<Pixels> {
        let selected_layer_capture = self.version == 500;
        let mut output = surface(
            size.0,
            size.1,
            [0, 0, 0, u8::from(selected_layer_capture) * 255],
        )?;
        if let Some(texture) = &layer.texture {
            // The selected-layer call provides no fade or transition textures.
            let clip = Rect::image(&output);
            layer.texture_draw(self.version, (0, 0), clip).readback_on(
                &mut output,
                texture.bitmap(),
                &self.texture_device,
            );
        }
        Ok(output)
    }

    /// Draws a group with its own origin as (0, 0). Unclipped groups inside
    /// it still extend over the canvas, not over the copied surface.
    pub fn copy_group(
        &self,
        group: &str,
        size: (i64, i64),
        canvas: (i64, i64),
    ) -> io::Result<Pixels> {
        self.compose(group, size, canvas, [0; 4], false)
    }

    fn compose(
        &self,
        group: &str,
        size: (i64, i64),
        canvas: (i64, i64),
        clear: [u8; 4],
        only_textures: bool,
    ) -> io::Result<Pixels> {
        let mut out = surface(size.0, size.1, clear)?;
        let clip = Rect::image(&out);
        let members = self.members();
        let groups = groups(&members);
        GroupDraw {
            scene: self,
            groups: &groups,
            canvas,
            only_textures,
            rendering_mask: Cell::default(),
            legacy_products: Cell::default(),
            workers: None,
        }
        .draw(
            group,
            &mut out,
            (0, 0),
            clip,
            128 * 1024 * 1024,
            clear[3] == 255,
        )?;
        Ok(out)
    }

    /// Each group's layers in drawing order. Top-level windows other than
    /// the main one are drawn on their own.
    fn members(&self) -> Members<'_> {
        let mut groups: Members<'_> = BTreeMap::new();
        for (key, layer) in &self.layers {
            let parent = layer_parent(&key.0);
            if key.0.starts_with(":/") && parent == ":/" {
                continue;
            }
            groups.entry(parent).or_default().push((key, layer));
        }
        for members in groups.values_mut() {
            match self.stacking {
                Stacking::NewestAbove => {
                    members.sort_unstable_by_key(|(_, layer)| (layer.z, layer.order));
                }
                Stacking::NewestBelow => {
                    members.sort_unstable_by_key(|(_, layer)| {
                        (
                            layer.inserted_z.unwrap_or(layer.z),
                            std::cmp::Reverse(layer.order),
                        )
                    });
                }
            }
        }
        groups
    }

    /// Where each layer reachable from `group` would draw, and how. 555
    /// marks a changed layer's whole bitmap, at its own and its parents'
    /// positions, whether or not it is visible or clipped (0x410550), and
    /// clips the mark to the sets above it (0x41060c).
    pub(crate) fn marks(&self, group: &str) -> BTreeMap<(String, i64), Mark> {
        let members = self.members();
        let mut marks = BTreeMap::new();
        let mut chain = Vec::new();
        mark_group(&members, group, (0, 0), None, &mut chain, &mut marks);
        marks
    }

    /// Layers that changed within the frame, even if they changed back.
    pub(crate) fn retouched(&self) -> &BTreeSet<(String, i64)> {
        &self.retouched
    }

    /// Starts the next frame's record of changes.
    pub fn presented(&mut self) {
        self.touched.clear();
        self.retouched.clear();
    }

    /// Redraws `clip` of a kept canvas from the topmost layer that hides
    /// everything below it. Without one the area is cleared first
    /// (0x404a51, 0x4034b8). The workers keep their registers.
    pub(crate) fn redraw(
        &self,
        group: &str,
        canvas: &mut Pixels,
        clip: Rect,
        workers: &[Cell<u32>],
    ) -> io::Result<()> {
        let clip = clip.intersect(Rect::image(canvas));
        let size = (i64::from(canvas.width()), i64::from(canvas.height()));
        let members = self.members();
        let groups = groups(&members);
        let draw = GroupDraw {
            scene: self,
            groups: &groups,
            canvas: size,
            only_textures: false,
            rendering_mask: Cell::default(),
            legacy_products: Cell::default(),
            workers: Some(workers),
        };
        // A layer that hides the area copies every pixel of it.
        let covered = groups.get(group).is_some_and(|members| {
            members
                .iter()
                .any(|&(id, member)| draw.covers(id, member, (0, 0), clip))
        });
        if !covered && clip.left < clip.right {
            let stride = 4 * size.0 as usize;
            for y in clip.top..clip.bottom {
                let row = y as usize * stride;
                let left = row + 4 * clip.left as usize;
                let right = row + 4 * clip.right as usize;
                for pixel in (**canvas)[left..right].as_chunks_mut::<4>().0 {
                    *pixel = [0, 0, 0, 255];
                }
            }
        }
        draw.draw(group, canvas, (0, 0), clip, 128 * 1024 * 1024, true)
    }
}

type Members<'a> = BTreeMap<&'a str, Vec<(&'a (String, i64), &'a Layer)>>;

fn groups<'a>(members: &Members<'a>) -> Groups<'a> {
    members
        .iter()
        .map(|(group, layers)| {
            (
                *group,
                layers
                    .iter()
                    .map(|(key, layer)| (key.0.as_str(), *layer))
                    .collect(),
            )
        })
        .collect()
}

/// A bitmap by identity. The weak reference keeps its address from being
/// reused, and an edit in place then moves the pixels to a new address
/// without copying them (`Arc::make_mut`).
#[derive(Clone)]
enum Picture {
    Solid((i64, i64), [u8; 4]),
    Image(Weak<Pixels>, Option<bool>),
}

impl Picture {
    fn of(bitmap: &Bitmap) -> Self {
        match bitmap {
            Bitmap::Solid { size, color } => Self::Solid(*size, *color),
            Bitmap::Image { pixels, alpha } => Self::Image(Arc::downgrade(pixels), *alpha),
        }
    }
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Solid(size, color), Self::Solid(other_size, other_color)) => {
                size == other_size && color == other_color
            }
            (Self::Image(pixels, alpha), Self::Image(other_pixels, other_alpha)) => {
                Weak::ptr_eq(pixels, other_pixels) && alpha == other_alpha
            }
            _ => false,
        }
    }
}

/// The state of one layer that its drawing reads.
#[derive(Clone, PartialEq)]
struct Look {
    position: (i64, i64),
    clip: (Option<i64>, Option<i64>),
    opacity: u16,
    transition: Transition,
    dib_mask: (Option<(String, i64)>, bool, (i32, i32)),
    bitmap: Option<Picture>,
    texture: Option<Picture>,
    transform: TextureTransform,
    texture_state: (u16, u32, i8, Option<i8>),
    visible: bool,
    stacking: (i64, u64, Option<i64>),
    blend: Blend,
}

impl Look {
    fn of(layer: &Layer) -> Self {
        Self {
            position: layer.position,
            clip: layer.clip,
            opacity: layer.opacity,
            transition: layer.transition.clone(),
            dib_mask: (
                layer.dib_mask.id.clone(),
                layer.dib_mask.enabled,
                layer.dib_mask.offset,
            ),
            bitmap: layer.bitmap.as_ref().map(Picture::of),
            texture: layer
                .texture
                .as_ref()
                .map(|texture| Picture::of(texture.bitmap())),
            transform: layer.transform,
            texture_state: (
                layer.texture_saturation,
                layer.texture_modulation,
                layer.texture_quality,
                layer.texture_mode,
            ),
            visible: layer.visible,
            stacking: (layer.z, layer.order, layer.inserted_z),
            blend: layer.blend,
        }
    }
}

/// A layer's canvas rectangle and the state of it and its parents.
pub(crate) struct Mark {
    pub(crate) rect: Option<Rect>,
    looks: Vec<Look>,
}

impl Mark {
    pub(crate) fn same(&self, other: &Self) -> bool {
        self.rect == other.rect && self.looks == other.looks
    }
}

/// Marks the members of `group`. `sets` is the part of the canvas inside
/// every parent set that has a size: 0x41060c clips a mark to each such
/// set on the way up and drops one that falls entirely outside, so later
/// parents never see it. A set without a size passes marks through.
fn mark_group(
    members: &Members<'_>,
    group: &str,
    offset: (i64, i64),
    sets: Option<Rect>,
    chain: &mut Vec<Look>,
    marks: &mut BTreeMap<(String, i64), Mark>,
) {
    let Some(layers) = members.get(group) else {
        return;
    };
    for &(key, layer) in layers {
        let origin = (
            offset.0.saturating_add(layer.position.0),
            offset.1.saturating_add(layer.position.1),
        );
        let look = Look::of(layer);
        let picture = layer
            .texture
            .as_ref()
            .map(Texture::bitmap)
            .or(layer.bitmap.as_ref());
        let rect = picture
            .map(|bitmap| {
                let (width, height) = bitmap.size();
                let rect = Rect::new(origin.0, origin.1, width, height);
                sets.map_or(rect, |sets| rect.intersect(sets))
            })
            .filter(|rect| rect.left < rect.right && rect.top < rect.bottom);
        let mut looks = chain.clone();
        looks.push(look.clone());
        marks.insert(key.clone(), Mark { rect, looks });
        if key.0.ends_with('/') && members.contains_key(key.0.as_str()) {
            let sets = match layer.clip {
                (Some(width), Some(height)) if width != 0 && height != 0 => {
                    let set = Rect::new(origin.0, origin.1, width, height);
                    Some(sets.map_or(set, |sets| sets.intersect(set)))
                }
                _ => sets,
            };
            chain.push(look);
            mark_group(members, &key.0, origin, sets, chain, marks);
            chain.pop();
        }
    }
}

fn scene_key(name: &str, number: i64) -> (String, i64) {
    let (name, number) = borrowed_key(name, number);
    (name.into_owned(), number)
}

fn borrowed_key(name: &str, number: i64) -> (Cow<'_, str>, i64) {
    let (key, number) = crate::layer_key(name.as_bytes(), number);
    // The shared key only removes an ASCII suffix or appends ASCII digits.
    let key = match key {
        Cow::Borrowed(key) => Cow::Borrowed(&name[..key.len()]),
        Cow::Owned(key) => String::from_utf8(key)
            .expect("layer key preserves UTF-8")
            .into(),
    };
    (key, number)
}

/// A key of [`Scene::layers`], owned or not. Scripts look layers up several
/// times per command, and most of those need no key of their own.
trait LayerName {
    fn parts(&self) -> (&str, i64);
}

impl LayerName for (String, i64) {
    fn parts(&self) -> (&str, i64) {
        (&self.0, self.1)
    }
}

impl LayerName for (&str, i64) {
    fn parts(&self) -> (&str, i64) {
        *self
    }
}

impl<'a> Borrow<dyn LayerName + 'a> for (String, i64) {
    fn borrow(&self) -> &(dyn LayerName + 'a) {
        self
    }
}

impl PartialEq for dyn LayerName + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for dyn LayerName + '_ {}

impl PartialOrd for dyn LayerName + '_ {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for dyn LayerName + '_ {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.parts().cmp(&other.parts())
    }
}

fn layer_parent(id: &str) -> &str {
    id.trim_end_matches('/')
        .rfind('/')
        .map_or("", |index| &id[..=index])
}

fn local_point(layer: &Layer, point: (i64, i64)) -> Option<(i64, i64)> {
    let x = point.0.checked_sub(layer.position.0)?;
    let y = point.1.checked_sub(layer.position.1)?;
    if layer.clip.0.is_some_and(|width| !(0..width).contains(&x))
        || layer.clip.1.is_some_and(|height| !(0..height).contains(&y))
    {
        return None;
    }
    Some((x, y))
}

fn draw_layer(
    scene: &Scene,
    layer: &Layer,
    bitmap: &Bitmap,
    out: &mut Pixels,
    origin: (i64, i64),
    bounds: Rect,
    (readback, native_rows, group_mask, registers): (bool, bool, Option<&Bitmap>, Registers<'_>),
) -> io::Result<()> {
    let transition = &layer.transition;
    let dib_mask = (scene.version == 247 && layer.dib_mask.enabled)
        .then(|| scene.bitmap_at(&layer.dib_mask.id))
        .flatten();
    let bitmap = layer.texture.as_ref().map_or(bitmap, Texture::bitmap);
    if transition.texture.enabled {
        let texture_input = |key| {
            if layer.texture.is_some() {
                scene.texture_at(key)
            } else {
                scene.bitmap_at(key).map(TextureInput::Bitmap)
            }
        };
        let device = (scene.version, readback, &scene.texture_device);
        let mask = texture_input(&transition.mask);
        if let Some(mask) = mask.filter(|_| transition.precision > 0) {
            return draw_texture(
                layer,
                bitmap,
                (Some(mask), None),
                out,
                origin,
                bounds,
                device,
            );
        }
        if transition.texture.progress > 0
            && let Some(other) = texture_input(&transition.texture.target)
        {
            return draw_texture(
                layer,
                bitmap,
                (None, Some(other)),
                out,
                origin,
                bounds,
                device,
            );
        }
    } else if let Some(mask) = group_mask
        .or_else(|| scene.bitmap_at(&transition.mask))
        .filter(|_| transition.progress < 256)
    {
        // The native rows blend onto an opaque output. A layer set keeps
        // coverage in its own alpha, as the plain blit does below.
        let native_rows = native_rows && scene.version != 0 && !scene.byte_masks;
        let version = if native_rows { scene.version } else { 0 };
        draw_transition(
            layer,
            bitmap,
            mask,
            (version, scene.byte_masks, dib_mask),
            out,
            origin,
            bounds,
        )?;
        if native_rows {
            let (width, height) = bitmap.size();
            let drawn = Rect::new(origin.0, origin.1, width, height).intersect(bounds);
            for y in drawn.top..drawn.bottom {
                for x in drawn.left..drawn.right {
                    out.get_pixel_mut(x as u32, y as u32)[3] = 255;
                }
            }
        }
        return Ok(());
    }
    if layer.texture.is_some() {
        let parent = (
            origin.0.saturating_sub(layer.position.0),
            origin.1.saturating_sub(layer.position.1),
        );
        let draw = layer.texture_draw(scene.version, parent, bounds);
        if readback {
            draw.readback_on(out, bitmap, &scene.texture_device);
        } else {
            draw.draw_on(out, bitmap, &scene.texture_device);
        }
    } else if native_rows && scene.version != 0 {
        let row = SoftwareBlend {
            version: scene.version,
            opacity: layer.opacity,
            blend: layer.blend,
            source_alpha: (!scene.byte_masks || layer.dib_mask.enabled) && bitmap.has_alpha(),
            target_alpha: false,
        };
        if scene.version == 247 {
            if !blit_four_leaf(out, bitmap, dib_mask, origin, bounds, row, registers) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "CG MID sizes differ",
                ));
            }
        } else {
            match bitmap {
                Bitmap::Image { pixels, .. } => {
                    blit_native_rows(out, pixels, origin, bounds, row, registers);
                }
                Bitmap::Solid { size, color } => {
                    blit_native_solid(out, *color, *size, origin, bounds, row, registers);
                }
            }
        }
    } else {
        bitmap.draw(out, origin, bounds, layer.opacity, layer.blend);
    }
    Ok(())
}

type Groups<'a> = BTreeMap<&'a str, Vec<(&'a str, &'a Layer)>>;

struct GroupDraw<'a> {
    scene: &'a Scene,
    groups: &'a Groups<'a>,
    canvas: (i64, i64),
    only_textures: bool,
    rendering_mask: Cell<bool>,
    legacy_products: Cell<[i32; 2]>,
    /// The 555 drawing workers' registers, kept with a retained canvas.
    workers: Option<&'a [Cell<u32>]>,
}

impl GroupDraw<'_> {
    fn group_mask(&self, layer: &Layer, scratch_bytes: i64) -> io::Result<Option<Bitmap>> {
        let Some(key) = &layer.transition.mask else {
            return Ok(None);
        };
        if layer.transition.progress >= 256
            || layer.transition.texture.enabled
            || !self.groups.contains_key(key.0.as_str())
            || self.rendering_mask.get()
        {
            return Ok(None);
        }
        let Some(group) = self.scene.get(&key.0, key.1) else {
            return Ok(None);
        };
        let (width, height) = group.bitmap.as_ref().map_or(self.canvas, Bitmap::size);
        let width = group.clip.0.unwrap_or(width);
        let height = group.clip.1.unwrap_or(height);
        let bytes = width.saturating_mul(height).saturating_mul(4);
        if bytes > scratch_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "layer-set mask exceeds the scratch pixel limit",
            ));
        }
        let mut pixels = surface(width, height, [0, 0, 0, 255])?;
        let area = Rect::image(&pixels);
        // Mask lookup reads a backing surface. It does not recurse into
        // another mask lookup while the group is being painted, and leaves
        // the registers of the layer loop alone.
        let products = self.legacy_products.get();
        let workers: Vec<u32> = self.workers.into_iter().flatten().map(Cell::get).collect();
        self.rendering_mask.set(true);
        let result = self.draw(
            &key.0,
            &mut pixels,
            (0, 0),
            area,
            scratch_bytes - bytes,
            true,
        );
        self.rendering_mask.set(false);
        self.legacy_products.set(products);
        for (worker, value) in self.workers.into_iter().flatten().zip(workers) {
            worker.set(value);
        }
        result?;
        Ok(Some(Bitmap::with_native_alpha(pixels, false)))
    }

    /// Whether nothing below a layer of 247 or 555 can be seen in `clip`.
    /// 555 draws a layer set's members straight into the window and marks
    /// the set at +0xa8 when it does (0x404a51). The search needs that mark
    /// clear (0x405e6a), so a 555 set never hides the layers below it.
    fn covers(&self, id: &str, layer: &Layer, offset: (i64, i64), clip: Rect) -> bool {
        let clip_or = |size: (i64, i64)| {
            (
                layer.clip.0.unwrap_or(size.0),
                layer.clip.1.unwrap_or(size.1),
            )
        };
        let (size, alpha) = if id.ends_with('/') && self.groups.contains_key(id) {
            if self.scene.version == 555 {
                return false;
            }
            (clip_or(self.canvas), false)
        } else if let Some(bitmap) = &layer.bitmap {
            let (size, clip) = (bitmap.size(), clip_or(bitmap.size()));
            let size = (size.0.min(clip.0), size.1.min(clip.1));
            (size, bitmap.has_alpha())
        } else {
            return false;
        };
        let x = offset.0.saturating_add(layer.position.0);
        let y = offset.1.saturating_add(layer.position.1);
        matches!(self.scene.version, 247 | 555)
            && !self.only_textures
            && layer.visible
            && layer.texture.is_none()
            && layer.blend == Blend::Normal
            && layer.opacity == 256
            && layer.dib_mask.id.is_none()
            && !alpha
            && (layer.transition.mask.is_none() || layer.transition.progress == 256)
            && x <= clip.left
            && y <= clip.top
            && x.saturating_add(size.0) >= clip.right
            && y.saturating_add(size.1) >= clip.bottom
    }

    fn draw(
        &self,
        group: &str,
        out: &mut Pixels,
        offset: (i64, i64),
        clip: Rect,
        scratch_bytes: i64,
        native_rows: bool,
    ) -> io::Result<()> {
        if let Some(members) = self.groups.get(group) {
            // 247 and 555 start at the topmost layer that hides everything
            // below it (247 0x4042bf-0x404400, 555 0x404a51).
            let start = members
                .iter()
                .rposition(|&(id, member)| native_rows && self.covers(id, member, offset, clip))
                .unwrap_or(0);
            for &(id, member) in &members[start..] {
                if !member.visible || member.opacity == 0 || member.transition.hidden() {
                    continue;
                }
                let origin = (
                    offset.0.saturating_add(member.position.0),
                    offset.1.saturating_add(member.position.1),
                );
                let mut bounds = clip;
                if let Some(width) = member.clip.0 {
                    bounds.left = bounds.left.max(origin.0);
                    bounds.right = bounds.right.min(origin.0.saturating_add(width));
                }
                if let Some(height) = member.clip.1 {
                    bounds.top = bounds.top.max(origin.1);
                    bounds.bottom = bounds.bottom.min(origin.1.saturating_add(height));
                }
                if bounds.left >= bounds.right || bounds.top >= bounds.bottom {
                    continue;
                }
                let group_mask = self.group_mask(member, scratch_bytes)?;
                let draw_state = (
                    self.only_textures,
                    native_rows,
                    group_mask.as_ref(),
                    Registers {
                        products: Some(&self.legacy_products),
                        workers: self.workers,
                    },
                );
                let scratch_bytes = scratch_bytes
                    - group_mask.as_ref().map_or(0, |mask| {
                        let (w, h) = mask.size();
                        w * h * 4
                    });
                if !id.ends_with('/') || !self.groups.contains_key(id) {
                    if let Some(bitmap) = member.texture.as_ref().map(Texture::bitmap).or({
                        if self.only_textures {
                            None
                        } else {
                            member.bitmap.as_ref()
                        }
                    }) {
                        draw_layer(self.scene, member, bitmap, out, origin, bounds, draw_state)?;
                    }
                    continue;
                }
                let effect = &member.transition;
                let has_input = |key| {
                    if member.texture.is_some() {
                        self.scene.texture_at(key).is_some()
                    } else {
                        self.scene.bitmap_at(key).is_some()
                    }
                };
                let varying_mask = if effect.texture.enabled {
                    has_input(&effect.mask) && effect.precision > 0
                } else {
                    (group_mask.is_some() || self.scene.bitmap_at(&effect.mask).is_some())
                        && effect.progress < 256
                };
                let varying_texture = effect.texture.enabled
                    && effect.texture.progress > 0
                    && has_input(&effect.texture.target);
                // A mask samples the whole group in its original coordinates.
                // 247 paints a group into its own bitmap.
                let area = if varying_mask || varying_texture || self.scene.version == 247 {
                    Rect::new(
                        origin.0,
                        origin.1,
                        member.clip.0.unwrap_or(self.canvas.0),
                        member.clip.1.unwrap_or(self.canvas.1),
                    )
                } else {
                    bounds
                };
                let width = area.right.saturating_sub(area.left);
                let height = area.bottom.saturating_sub(area.top);
                let bytes = width.saturating_mul(height).saturating_mul(4);
                if bytes > scratch_bytes {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "nested layer sets exceed 128 MiB of scratch pixels",
                    ));
                }
                let opaque = !self.only_textures
                    && (self.scene.byte_masks
                        || self.scene.version == 481
                            && member.clip.0.is_some()
                            && member.clip.1.is_some());
                let mut combined = surface(width, height, [0, 0, 0, if opaque { 255 } else { 0 }])?;
                let local = Rect::image(&combined);
                let relative = (
                    origin.0.saturating_sub(area.left),
                    origin.1.saturating_sub(area.top),
                );
                if let Some(bitmap) = &member.bitmap
                    && !self.only_textures
                {
                    bitmap.draw(&mut combined, relative, local, 256, Blend::Normal);
                }
                self.draw(
                    id,
                    &mut combined,
                    relative,
                    local,
                    scratch_bytes - bytes,
                    opaque,
                )?;
                if !varying_mask && !varying_texture && !opaque {
                    blit(
                        out,
                        &combined,
                        (area.left, area.top),
                        bounds,
                        member.opacity,
                        member.blend,
                    );
                } else {
                    let bitmap = if opaque {
                        Bitmap::with_native_alpha(combined, false)
                    } else {
                        combined.into()
                    };
                    draw_layer(
                        self.scene,
                        member,
                        &bitmap,
                        out,
                        (area.left, area.top),
                        bounds,
                        draw_state,
                    )?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_names_use_exact_decimal_suffixes_and_nested_names() {
        let mut scene = Scene::default();
        for (name, number, x) in [
            ("x", 0, 11),
            ("x.0", 0, 23),
            ("x", 2, 37),
            ("x.00", 0, 41),
            ("x.0", 2, 53),
            ("x", i64::MIN, 67),
        ] {
            scene
                .get_mut(name, number, true)
                .unwrap()
                .unwrap()
                .position
                .0 = x;
        }
        for (name, x) in [
            ("x", 11),
            ("x.0", 23),
            ("x.2", 37),
            ("x.00", 41),
            ("x.0.2", 53),
            ("x.-9223372036854775808", 67),
        ] {
            assert_eq!(scene.get(name, 0).map(|layer| layer.position.0), Some(x));
        }
        for name in ["x.+2", "x.02", "x.-0"] {
            assert!(scene.get(name, 0).is_none(), "{name}");
        }
    }

    #[test]
    fn ending_an_image_removes_only_the_exact_name_and_groups_need_a_node() {
        let mut scene = Scene::default();
        for (name, number) in [("x", 0), ("x", 2), ("x.0", 0), ("g/child", 0)] {
            scene.get_mut(name, number, true).unwrap();
        }
        scene.remove("x", None);
        assert!(scene.get("x", 0).is_none());
        assert!(scene.get("x.0", 0).is_some());
        assert!(scene.get("x", 2).is_some());
        scene.remove("g/", None);
        assert!(scene.get("g/child", 0).is_some());
        scene.get_mut("g/", 0, true).unwrap();
        scene.get_mut("g/sub/", 0, true).unwrap();
        scene.get_mut("g/sub/child", 3, true).unwrap();
        scene.get_mut("g.1", 0, true).unwrap();
        scene.remove("g/", None);
        assert!(scene.get("g/", 0).is_none());
        assert!(scene.get("g/child", 0).is_none());
        assert!(scene.get("g/sub/child", 3).is_none());
        assert!(scene.get("g.1", 0).is_some());
    }

    fn four_leaf(layers: &[(&str, [u8; 4], u16)]) -> Scene {
        let mut scene = Scene {
            version: 247,
            byte_masks: true,
            ..Scene::default()
        };
        for (z, &(name, color, opacity)) in layers.iter().enumerate() {
            let layer = scene.get_mut(name, 0, true).unwrap().unwrap();
            if !name.ends_with('/') {
                let image = Pixels::from_pixel(4, 1, Pixel(color));
                layer.bitmap = Some(Bitmap::with_native_alpha(image, color[3] != 255));
            }
            layer.visible = true;
            layer.opacity = opacity;
            layer.dib_mask.enabled = true;
            layer.z = z as i64;
        }
        scene
    }

    fn red(scene: &Scene) -> Vec<u8> {
        let frame = scene.frame("", (4, 1), [0, 0, 0, 255]).unwrap();
        frame.pixels().map(|pixel| pixel[0]).collect()
    }

    // The expected values are those of the whole layer loop, 0x404280, which
    // ran with MM3 cleared.
    const PRODUCER: ([u8; 4], u16) = ([200, 200, 200, 180], 200);
    const PROBE: ([u8; 4], u16) = ([1, 1, 1, 254], 256);
    const OPAQUE: ([u8; 4], u16) = ([0, 0, 0, 255], 256);

    #[test]
    fn four_leaf_starts_at_the_topmost_layer_that_covers_the_frame() {
        let layers = [
            ("bottom", OPAQUE.0, OPAQUE.1),
            ("a", PRODUCER.0, PRODUCER.1),
            ("b", OPAQUE.0, OPAQUE.1),
            ("c", PROBE.0, PROBE.1),
        ];
        let scene = four_leaf(&layers);
        assert_eq!(red(&scene), [0; 4]);
        // Any difference from a plain covering layer lets `a` run first.
        let changed = |change: fn(&mut Layer)| {
            let mut scene = four_leaf(&layers);
            change(scene.get_mut("b", 0, false).unwrap().unwrap());
            red(&scene)[0]
        };
        assert_eq!(changed(|_| {}), 0);
        assert_ne!(changed(|layer| layer.position.0 = 1), 0);
        assert_ne!(changed(|layer| layer.position.0 = -1), 0);
        assert_ne!(changed(|layer| layer.position.1 = -1), 0);
        assert_ne!(changed(|layer| layer.position.1 = 1), 0);
        assert_ne!(changed(|layer| layer.clip.0 = Some(3)), 0);
        assert_ne!(changed(|layer| layer.visible = false), 0);
        assert_ne!(changed(|layer| layer.blend = Blend::Multiply), 0);
        assert_ne!(changed(|layer| layer.opacity = 255), 0);
        // An alpha plane rules it out even while the layer ignores it.
        let mark = |layer: &mut Layer| {
            layer.bitmap.as_mut().unwrap().mark_alpha();
            layer.dib_mask.enabled = false;
        };
        assert_ne!(changed(mark), 0);
        let name_mask = |layer: &mut Layer| layer.dib_mask.id = Some(("none".into(), 0));
        assert_ne!(changed(name_mask), 0);
        let fade = |layer: &mut Layer| {
            layer.transition.mask = Some(("none".into(), 0));
            layer.transition.progress = 255;
        };
        assert_ne!(changed(fade), 0);
        let faded = |layer: &mut Layer| {
            layer.transition.mask = Some(("none".into(), 0));
            layer.transition.progress = 256;
        };
        assert_eq!(changed(faded), 0);
        // A group covers with its own size.
        let layers = [
            ("a", PRODUCER.0, PRODUCER.1),
            ("b/", OPAQUE.0, OPAQUE.1),
            ("b/x", OPAQUE.0, OPAQUE.1),
            ("c", PROBE.0, PROBE.1),
        ];
        let mut scene = four_leaf(&layers);
        assert_eq!(red(&scene), [0; 4]);
        scene.get_mut("b/", 0, false).unwrap().unwrap().clip.0 = Some(3);
        assert_eq!(red(&scene)[0], 1);
    }

    #[test]
    fn four_leaf_groups_share_the_products_with_their_parents() {
        let scene = four_leaf(&[
            ("a/", OPAQUE.0, OPAQUE.1),
            ("a/x", PRODUCER.0, PRODUCER.1),
            ("b", PROBE.0, PROBE.1),
        ]);
        let mut alone = four_leaf(&[("b", PROBE.0, PROBE.1)]);
        assert_eq!(red(&alone), [0; 4]);
        assert_ne!(red(&scene)[0], 0);
        // Painting a group as a mask is not a draw of the layer loop.
        for (name, color, opacity) in [
            ("m/", OPAQUE.0, OPAQUE.1),
            ("m/x", PRODUCER.0, PRODUCER.1),
            ("a", [9, 9, 9, 3], 256),
            ("x", OPAQUE.0, OPAQUE.1),
        ] {
            let layer = alone.get_mut(name, 0, true).unwrap().unwrap();
            layer.visible = name != "m/";
            layer.opacity = opacity;
            layer.dib_mask.enabled = true;
            layer.z = -1;
            if !name.ends_with('/') {
                let image = Pixels::from_pixel(4, 1, Pixel(color));
                layer.bitmap = Some(Bitmap::with_native_alpha(image, color[3] != 255));
            }
        }
        let layer = alone.get_mut("x", 0, false).unwrap().unwrap();
        layer.transition.mask = Some(("m/".into(), 0));
        layer.transition.progress = 128;
        layer.transition.precision = 256;
        assert_eq!(red(&alone), [0; 4]);
    }

    #[test]
    fn four_leaf_draws_a_group_that_is_partly_outside_as_a_whole() {
        // The bytes keep the place in the packed groups that they have in
        // the group, also when only some of them are visible.
        for value in 0..=255 {
            let mut scene = four_leaf(&[
                ("a/", OPAQUE.0, OPAQUE.1),
                ("a/x", PRODUCER.0, PRODUCER.1),
                ("a/y", [value, 0, 0, 180], 200),
            ]);
            let whole = red(&scene);
            let layer = scene.get_mut("a/", 0, false).unwrap().unwrap();
            layer.position.0 = -2;
            assert_eq!(red(&scene), [whole[2], whole[3], 0, 0], "{value}");
        }
    }

    // The hash is that of the layer loop 0x404280 on the same scenes.
    #[test]
    fn four_leaf_carries_mmx_products_between_layers_past_scalar_modes() {
        let mut seed = 2_026_112_906_u32;
        let mut hash = 0xcbf29ce484222325_u64;
        for case in 0..3072 {
            let width = [1, 2, 3, 4, 5, 6, 7, 8, 9, 33, 100][case % 11];
            let opacity = [1, 127, 128, 129, 255, 256][case % 6];
            let mut scene = Scene {
                version: 247,
                byte_masks: true,
                ..Scene::default()
            };
            for (n, (mode, opacity)) in [(0, opacity), (1 + case % 18, 173), (0, 256)]
                .into_iter()
                .enumerate()
            {
                let image = Pixels::from_fn(width, 1, |_, _| {
                    Pixel(std::array::from_fn(|_| {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        (seed >> 24) as u8
                    }))
                });
                let layer = scene
                    .get_mut(&format!("layer{n}"), 0, true)
                    .unwrap()
                    .unwrap();
                layer.bitmap = Some(Bitmap::with_native_alpha(image, true));
                layer.visible = true;
                layer.opacity = opacity;
                layer.blend = Blend::from_mode(mode as i64).unwrap();
                layer.dib_mask.enabled = true;
                layer.z = n as i64;
            }
            for byte in scene
                .frame("", (width.into(), 1), [19, 41, 73, 255])
                .unwrap()
                .as_raw()
            {
                hash = (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
            }
        }
        assert_eq!(hash, 0x70627f28f544d0e9);
    }

    #[test]
    fn a_solid_put_into_a_kept_buffer_takes_the_target_flag() {
        let opaque = surface(2, 2, [9, 9, 9, 255]).unwrap();
        let mut layer = Layer {
            bitmap: Some(Bitmap::with_native_alpha(opaque, false)),
            ..Layer::default()
        };
        let solid = Bitmap::solid(2, 2, [1, 2, 3, 40]).unwrap();
        layer.set_resized_bitmap(solid, true, true).unwrap();
        let bitmap = layer.bitmap.unwrap();
        assert!(!bitmap.has_alpha());
        assert_eq!(bitmap.pixel((0, 0)), Some([1, 2, 3, 40]));
    }

    #[test]
    fn a_cropped_picture_keeps_its_alpha_mark() {
        for alpha in [254, 255] {
            let picture = Bitmap::from(surface(2, 2, [1, 2, 3, alpha]).unwrap());
            for rect in [Rect::new(0, 0, 1, 1), Rect::new(0, 0, 2, 2)] {
                let part = picture.cropped(rect).unwrap();
                assert_eq!(part.has_alpha(), picture.has_alpha(), "{alpha}");
            }
            // The mark also outlives a mask whose values are all 255.
            let mut marked = picture.clone();
            marked.mark_alpha();
            assert!(marked.cropped(Rect::new(0, 0, 1, 1)).unwrap().has_alpha());
            assert!(marked.resized(3, 3, false).unwrap().has_alpha());
        }
    }

    #[test]
    fn c2_coverage_canvas_padding_tracks_the_fill_alpha() {
        let source = Bitmap::with_native_alpha(surface(2, 1, [53, 13, 179, 41]).unwrap(), false);
        let rect = Rect::new(-1, 0, 3, 1);
        let opaque = source.on_canvas(rect, [0, 0, 0, 255]).unwrap();
        assert!(!opaque.has_alpha());
        assert_eq!(opaque.pixel((0, 0)), Some([0, 0, 0, 255]));
        assert_eq!(opaque.pixel((1, 0)), Some([53, 13, 179, 41]));
        let transparent = source.cropped(rect).unwrap();
        assert!(transparent.has_alpha());
        assert_eq!(transparent.pixel((0, 0)), Some([0; 4]));
        let color = [71, 38, 209, 255];
        let solid = Bitmap::solid(2, 1, color).unwrap();
        let expanded = solid.on_canvas(rect, color).unwrap();
        assert!(matches!(
            expanded,
            Bitmap::Solid {
                size: (3, 1),
                color: [71, 38, 209, 255]
            }
        ));
    }

    #[test]
    fn c2_coverage_bitmap_budget_counts_texture_only_storage_and_deduplicates_it() {
        let mut scene = Scene::default();
        let image = Bitmap::from(surface(2, 3, [53, 13, 179, 41]).unwrap());
        let texture = Texture::upload(&image);
        let layer = scene.get_mut("image", 0, true).unwrap().unwrap();
        layer.bitmap = Some(image);
        layer.texture = Some(texture);
        assert_eq!(scene.bitmap_bytes(), 24);
        scene.get_mut("image", 0, false).unwrap().unwrap().bitmap = None;
        assert_eq!(scene.bitmap_bytes(), 24);
    }

    #[test]
    fn an_empty_bitmap_draws_nothing_and_accepts_every_bitmap_operation() {
        for size in [(0, 5), (5, 0), (0, 0)] {
            assert!(Bitmap::solid(size.0, -1, [0; 4]).is_err());
            assert!(Bitmap::solid(8193, size.1, [0; 4]).is_err());
            let mut empty = Bitmap::solid(size.0, size.1, [0, 0, 0, 255]).unwrap();
            assert_eq!(empty.size(), size);
            let mut out = surface(2, 2, [9; 4]).unwrap();
            let clip = Rect::image(&out);
            empty.draw(&mut out, (0, 0), clip, 256, Blend::Normal);
            assert!(out.pixels().all(|pixel| pixel.0 == [9; 4]));
            let grown = empty.cropped(Rect::new(-1, -1, 2, 2)).unwrap();
            assert_eq!(grown.size(), (2, 2));
            assert_eq!(grown.pixel((1, 1)), Some([0; 4]));
            assert_eq!(empty.pixels_mut().unwrap().dimensions().0, size.0 as u32);
            assert_eq!(empty.size(), size);
            assert_eq!(empty.resized(3, 3, true).unwrap().size(), (3, 3));
            let first = Bitmap::solid(1, 1, [1; 4]).unwrap();
            let fade = crate::BitmapFade::Crossfade(9);
            let mut target = Bitmap::solid(1, 1, [7; 4]).unwrap();
            assert!(!target.apply_fade(&first, &empty, (0, 0), fade).unwrap());
            assert_eq!(target.pixel((0, 0)), Some([7; 4]));
        }
    }

    #[test]
    fn a_group_without_a_mask_bitmap_draws_like_an_ordinary_group() {
        let mut scene = Scene::default();
        scene.get_mut("bare", 0, true).unwrap().unwrap();
        let image = scene.get_mut("set/image", 0, true).unwrap().unwrap();
        image.bitmap = Some(Bitmap::solid(1, 1, [200, 100, 0, 255]).unwrap());
        for name in ["absent", "bare"] {
            for textured in [false, true] {
                let group = scene.get_mut("set/", 0, true).unwrap().unwrap();
                // Sampling a mask over this extent would exceed the scratch limit.
                group.clip = (Some(7000), Some(7000));
                group.opacity = 128;
                group.transition.mask = Some((name.to_owned(), 0));
                group.transition.progress = 128;
                group.transition.precision = 64;
                group.transition.texture.enabled = textured;
                group.transition.texture.target = Some((name.to_owned(), 0));
                group.transition.texture.progress = 128;
                let pixels = scene.frame("", (1, 1), [0, 0, 0, 255]).unwrap();
                assert_eq!(pixels.get_pixel(0, 0).0, [100, 50, 0, 255]);
            }
        }
    }

    #[test]
    fn a_mask_is_sampled_from_the_same_backend_as_its_layer() {
        let mut scene = Scene {
            version: 555,
            ..Scene::default()
        };
        let mask = scene.get_mut("mask", 0, true).unwrap().unwrap();
        mask.visible = false;
        mask.bitmap = Some(Bitmap::solid(1, 1, [0, 0, 255, 255]).unwrap());
        mask.texture = Some(Texture::upload(
            &Bitmap::solid(1, 1, [255, 0, 0, 255]).unwrap(),
        ));
        let color = [197, 103, 61, 255];
        let layer = scene.get_mut("src", 0, true).unwrap().unwrap();
        layer.bitmap = Some(Bitmap::solid(1, 1, color).unwrap());
        layer.transition.mask = Some(("mask".into(), 0));
        layer.transition.progress = 128;
        layer.transition.precision = 256;
        let render = |scene: &Scene| {
            scene
                .frame("", (1, 1), [0, 0, 0, 255])
                .unwrap()
                .get_pixel(0, 0)
                .0
        };
        assert_eq!(render(&scene), color);
        let layer = scene.get_mut("src", 0, false).unwrap().unwrap();
        layer.texture = layer.bitmap.as_ref().map(Texture::upload);
        layer.transition.texture.enabled = true;
        assert_eq!(render(&scene), [0, 0, 0, 255]);
    }

    #[test]
    fn texture_frame_excludes_group_cpu_backdrops() {
        let mut scene = Scene {
            version: 555,
            ..Scene::default()
        };
        let group = scene.get_mut("group/", 0, true).unwrap().unwrap();
        group.bitmap = Some(Bitmap::solid(10, 1, [19, 83, 189, 255]).unwrap());
        let child = scene.get_mut("group/child", 0, true).unwrap().unwrap();
        let child_color = [57, 149, 37, 255];
        child.texture = Some(Texture::upload(&Bitmap::solid(1, 1, child_color).unwrap()));
        let frame = scene.texture_frame("", (10, 1)).unwrap();
        assert_eq!(frame.get_pixel(0, 0).0, child_color);
        assert_eq!(frame.get_pixel(8, 0).0, [0; 4]);

        let group = scene.get_mut("group/", 0, false).unwrap().unwrap();
        group.texture = group.bitmap.as_ref().map(Texture::upload);
        group.transition.mask = Some(("mask".into(), 0));
        group.transition.progress = 128;
        group.transition.precision = 128;
        group.transition.texture.enabled = true;
        let mask = scene.get_mut("mask", 0, true).unwrap().unwrap();
        mask.visible = false;
        mask.texture = Some(Texture::upload(
            &Bitmap::solid(10, 1, [0, 0, 0, 255]).unwrap(),
        ));
        let frame = scene.texture_frame("", (10, 1)).unwrap();
        assert_eq!(frame.get_pixel(0, 0).0, [19, 83, 189, 255]);
    }

    #[test]
    fn hit_sample_keeps_transparent_pixels_and_respects_ancestor_geometry() {
        let mut scene = Scene::default();
        let parent = scene.get_mut(":/w1/sub/", 0, true).unwrap().unwrap();
        parent.position = (10, 3);
        parent.clip.0 = Some(2);
        let layer = scene.get_mut(":/w1/sub/hit", 13, true).unwrap().unwrap();
        layer.position = (1, 1);
        layer.visible = false;
        layer.bitmap = Some(Bitmap::solid(4, 2, [4, 9, 20, 0]).unwrap());
        let pixel = |point| scene.pixel_at(":/w1/", ":/w1/sub/hit", 13, point);
        assert_eq!(pixel((11, 4)), Some([4, 9, 20, 0]));
        assert_eq!(pixel((10, 4)), None);
        assert_eq!(pixel((12, 4)), None);
        assert_eq!(pixel((11, 6)), None);
    }

    #[test]
    fn composites_z_order_visibility_and_group_alpha_after_children() {
        let mut scene = Scene::default();
        let back = scene.get_mut("background", 0, true).unwrap().unwrap();
        back.bitmap = Some(Bitmap::solid(3, 2, [0, 0, 200, 255]).unwrap());
        let group = scene.get_mut("group/", 0, true).unwrap().unwrap();
        group.clip = (Some(1), Some(1));
        group.position = (1, 0);
        group.z = 1;
        group.opacity = 128;
        for (id, z, color) in [
            ("group/front", 2, [200, 0, 0, 255]),
            ("group/back", 1, [0, 200, 0, 255]),
        ] {
            let layer = scene.get_mut(id, 0, true).unwrap().unwrap();
            layer.z = z;
            layer.bitmap = Some(Bitmap::solid(3, 2, color).unwrap());
        }
        let pixels = scene.frame("", (3, 2), [0; 4]).unwrap();
        assert_eq!(pixels.get_pixel(1, 0).0, [100, 0, 100, 255]);
        assert_eq!(pixels.get_pixel(2, 0).0, [0, 0, 200, 255]);
        scene.get_mut("group/", 0, false).unwrap().unwrap().visible = false;
        let pixels = scene.frame("", (3, 2), [0; 4]).unwrap();
        assert_eq!(pixels.get_pixel(1, 0).0, [0, 0, 200, 255]);
    }

    #[test]
    fn opaque_groups_isolate_blends_from_the_frame_background() {
        let mut scene = Scene::default();
        scene.get_mut("set/", 0, true).unwrap().unwrap();
        let leaf = scene.get_mut("set/image", 0, true).unwrap().unwrap();
        leaf.bitmap = Some(Bitmap::solid(1, 1, [64, 80, 96, 255]).unwrap());
        leaf.blend = Blend::Multiply;
        let pixels = scene.frame("", (1, 1), [11, 22, 33, 255]).unwrap();
        assert_eq!(pixels.get_pixel(0, 0).0, [64, 80, 96, 255]);
    }

    // 555 draws a layer set's members straight into the window. Drawing a
    // set marks it at +0xa8, and the covering search needs that mark clear
    // (0x405e6a), so a set never hides the layers below it (0x404a51).
    #[test]
    fn a_555_layer_set_does_not_hide_the_layers_below_it() {
        let mut scene = Scene {
            version: 555,
            ..Scene::default()
        };
        scene.get_mut("back", 0, true).unwrap().unwrap().bitmap =
            Some(Bitmap::solid(8, 4, [200, 100, 50, 255]).unwrap());
        scene.get_mut("ui/", 0, true).unwrap().unwrap();
        scene.get_mut("ui/a", 0, true).unwrap().unwrap().bitmap =
            Some(Bitmap::solid(2, 2, [10, 20, 30, 255]).unwrap());
        let pixels = scene.frame("", (8, 4), [0, 0, 0, 255]).unwrap();
        assert_eq!(pixels.get_pixel(0, 0).0[..3], [10, 20, 30]);
        assert_eq!(pixels.get_pixel(5, 2).0[..3], [200, 100, 50]);
    }

    #[test]
    fn shared_copies_count_once_against_a_pixel_limit() {
        let mut scene = Scene::default();
        assert!(!scene.bitmaps_exceed(0));
        let image = Bitmap::from(crate::surface(5, 2, [1, 2, 3, 255]).unwrap());
        for id in ["a", "b", "c"] {
            scene.get_mut(id, 0, true).unwrap().unwrap().bitmap = Some(image.clone());
        }
        assert!(scene.bitmaps_exceed(39));
        assert!(!scene.bitmaps_exceed(40));
        scene.get_mut("c", 0, true).unwrap().unwrap().bitmap =
            Some(crate::surface(5, 2, [1, 2, 3, 255]).unwrap().into());
        assert!(scene.bitmaps_exceed(79));
        assert!(!scene.bitmaps_exceed(80));
    }

    #[test]
    fn equal_z_layers_follow_the_stacking_and_restacking() {
        let top = |stacking, restack: bool| {
            let mut scene = Scene {
                stacking,
                ..Scene::default()
            };
            for (id, color) in [("a", [200, 0, 0, 255]), ("b", [0, 200, 0, 255])] {
                let layer = scene.get_mut(id, 0, true).unwrap().unwrap();
                layer.bitmap = Some(Bitmap::solid(1, 1, color).unwrap());
            }
            if restack {
                scene.restack("a", 0);
            }
            scene.frame("", (1, 1), [0; 4]).unwrap().get_pixel(0, 0).0
        };
        let (a, b) = ([200, 0, 0, 255], [0, 200, 0, 255]);
        assert_eq!(top(Stacking::NewestAbove, false), b);
        assert_eq!(top(Stacking::NewestBelow, false), a);
        assert_eq!(top(Stacking::NewestAbove, true), a);
        assert_eq!(top(Stacking::NewestBelow, true), b);
    }
}
