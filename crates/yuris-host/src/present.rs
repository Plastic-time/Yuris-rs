//! The window bitmap that 555 keeps between frames.
//!
//! A command that changes a layer marks the layer's whole bitmap rectangle
//! (0x410550 into 0x41060c), and the marks of one frame merge into one
//! rectangle. The next frame redraws only that rectangle (0x404a51) and
//! presents the whole kept bitmap. Rows that start inside a layer therefore
//! round the way the rectangle's edges select, and each drawing worker
//! carries its registers from one frame to the next.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;

use crate::scene::Mark;
use crate::{Pixels, Rect, Scene, surface};

pub struct Presenter {
    canvas: Option<Pixels>,
    full_redraw: bool,
    marks: BTreeMap<(String, i64), Mark>,
    workers: Vec<Cell<u32>>,
}

impl Presenter {
    /// `workers` is the number of drawing threads that split each layer's
    /// rows.
    pub fn new(workers: usize) -> Self {
        Self {
            canvas: None,
            full_redraw: false,
            marks: BTreeMap::new(),
            workers: vec![Cell::new(0); workers.max(1)],
        }
    }

    /// Refreshes the whole canvas for an explicit-root COPY2. The same
    /// repaint stays pending for window painting after the tasks, and the
    /// drawing workers keep their registers through both passes.
    pub fn refresh(&mut self, scene: &Scene, group: &str, size: (i64, i64)) -> io::Result<()> {
        self.full_redraw = true;
        self.present(scene, group, size)?;
        self.full_redraw = true;
        Ok(())
    }

    /// Redraws what changed since the last frame. The first frame and a new
    /// canvas size redraw everything.
    pub fn present(&mut self, scene: &Scene, group: &str, size: (i64, i64)) -> io::Result<()> {
        let marks = scene.marks(group);
        let dirty = self.dirty(scene, &marks, size);
        if self.shown(size).is_none() {
            self.canvas = Some(surface(size.0, size.1, [0, 0, 0, 255])?);
        }
        if let Some(rect) = dirty {
            let canvas = self.canvas.as_mut().expect("kept canvas");
            scene.redraw(group, canvas, rect, &self.workers)?;
        }
        self.marks = marks;
        self.full_redraw = false;
        Ok(())
    }

    /// The canvas that the last frame presented, if it has this size.
    pub fn shown(&self, size: (i64, i64)) -> Option<&Pixels> {
        self.canvas
            .as_ref()
            .filter(|canvas| (i64::from(canvas.width()), i64::from(canvas.height())) == size)
    }

    /// The canvas the next frame would present, leaving this one as it is.
    pub fn frame(&self, scene: &Scene, group: &str, size: (i64, i64)) -> io::Result<Pixels> {
        let marks = scene.marks(group);
        let dirty = self.dirty(scene, &marks, size);
        let mut canvas = match self.shown(size) {
            Some(canvas) => canvas.clone(),
            None => surface(size.0, size.1, [0, 0, 0, 255])?,
        };
        if let Some(rect) = dirty {
            scene.redraw(group, &mut canvas, rect, &self.workers.clone())?;
        }
        Ok(canvas)
    }

    fn dirty(
        &self,
        scene: &Scene,
        marks: &BTreeMap<(String, i64), Mark>,
        size: (i64, i64),
    ) -> Option<Rect> {
        let full = Rect::new(0, 0, size.0, size.1);
        if self.shown(size).is_some() && !self.full_redraw {
            changed(&self.marks, marks, scene.retouched(), full)
        } else {
            Some(full)
        }
        .filter(|rect| rect.left < rect.right && rect.top < rect.bottom)
    }
}

/// The rectangle around the old and new places of every layer that changed,
/// appeared or went away, or changed and changed back. Each place is first
/// clipped to the canvas, and one entirely outside it adds nothing
/// (0x41063c-0x410712).
fn changed(
    old: &BTreeMap<(String, i64), Mark>,
    new: &BTreeMap<(String, i64), Mark>,
    retouched: &BTreeSet<(String, i64)>,
    canvas: Rect,
) -> Option<Rect> {
    let mut dirty: Option<Rect> = None;
    let mut add = |rect: Option<Rect>| {
        if let Some(rect) = rect
            .map(|rect| rect.intersect(canvas))
            .filter(|rect| rect.left < rect.right && rect.top < rect.bottom)
        {
            dirty = Some(dirty.map_or(rect, |dirty| Rect {
                left: dirty.left.min(rect.left),
                top: dirty.top.min(rect.top),
                right: dirty.right.max(rect.right),
                bottom: dirty.bottom.max(rect.bottom),
            }));
        }
    };
    for (key, mark) in new {
        match old.get(key) {
            Some(previous) if previous.same(mark) => {}
            Some(previous) => {
                add(previous.rect);
                add(mark.rect);
            }
            None => add(mark.rect),
        }
    }
    for (key, previous) in old {
        if !new.contains_key(key) {
            add(previous.rect);
        }
    }
    for key in retouched {
        add(old.get(key).and_then(|mark| mark.rect));
        add(new.get(key).and_then(|mark| mark.rect));
    }
    dirty
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bitmap, Pixel};

    // A marked layer over an opaque one, a hidden 1x1 layer at x=1 and a
    // hidden one left of the window. The colors are drapri.exe's marked
    // Normal row (table 0x789a40 entry 0x412d34) run under Unicorn: from
    // x=0 the second pixel is half of a packed pair, while a row that
    // starts at x=1 draws it with the single-shift prefix.
    const PAIRED: [u8; 3] = [108, 99, 64];
    const FROM_X1: [u8; 3] = [107, 99, 65];

    fn scene() -> Scene {
        let mut scene = Scene::default();
        scene.version = 555;
        let image = |pixels: [[u8; 4]; 2], marked| {
            let pixels = Pixels::from_fn(2, 1, |x, _| Pixel(pixels[x as usize]));
            Some(Bitmap::with_native_alpha(pixels, marked))
        };
        let back = scene.get_mut("back", 0, true).unwrap().unwrap();
        back.bitmap = image([[184, 86, 157, 255], [128, 108, 18, 255]], false);
        let veil = scene.get_mut("veil", 0, true).unwrap().unwrap();
        veil.bitmap = image([[238, 163, 194, 216], [84, 90, 120, 118]], true);
        let dot = scene.get_mut("dot", 0, true).unwrap().unwrap();
        dot.bitmap = Some(Bitmap::solid(1, 1, [0, 0, 0, 255]).unwrap());
        dot.position = (1, 0);
        dot.visible = false;
        let far = scene.get_mut("far", 0, true).unwrap().unwrap();
        far.bitmap = Some(Bitmap::solid(2, 1, [0, 0, 0, 255]).unwrap());
        far.position = (-5, 0);
        far.visible = false;
        scene
    }

    /// The second pixel's color after the first frame and after `change`.
    fn frames(change: impl FnOnce(&mut Scene)) -> [[u8; 3]; 2] {
        frames_with(|_| {}, change)
    }

    /// As `frames`, with `setup` adding to the scene before the first frame.
    fn frames_with(
        setup: impl FnOnce(&mut Scene),
        change: impl FnOnce(&mut Scene),
    ) -> [[u8; 3]; 2] {
        let mut scene = scene();
        setup(&mut scene);
        let mut presenter = Presenter::new(4);
        let mut frame = |scene: &mut Scene| {
            presenter.present(scene, "", (2, 1)).unwrap();
            scene.presented();
            let [r, g, b, _] = presenter.canvas.as_ref().unwrap().get_pixel(1, 0).0;
            [r, g, b]
        };
        let first = frame(&mut scene);
        change(&mut scene);
        [first, frame(&mut scene)]
    }

    fn set_opacity(scene: &mut Scene, name: &str, opacity: u16) {
        scene.get_mut(name, 0, false).unwrap().unwrap().opacity = opacity;
    }

    #[test]
    fn a_partial_redraw_starts_its_rows_at_the_changed_rectangle() {
        assert_eq!(
            frames(|scene| set_opacity(scene, "dot", 100)),
            [PAIRED, FROM_X1]
        );
    }

    // 0x410550 marks every change, so one undone in the same frame still
    // redraws the layer's place.
    #[test]
    fn a_change_undone_within_the_frame_still_redraws() {
        let colors = frames(|scene| {
            set_opacity(scene, "dot", 100);
            set_opacity(scene, "dot", 256);
        });
        assert_eq!(colors, [PAIRED, FROM_X1]);
    }

    // 0x41063c-0x410712 drops a mark entirely outside the bitmap and clips
    // the rest before merging them.
    #[test]
    fn a_change_outside_the_window_does_not_widen_the_redraw() {
        let colors = frames(|scene| {
            set_opacity(scene, "dot", 100);
            set_opacity(scene, "far", 100);
        });
        assert_eq!(colors, [PAIRED, FROM_X1]);
    }

    // 0x410550 passes a mark up through each parent, and 0x41060c clips it
    // to every parent set that has a size, dropping it when nothing is left.
    // Here a hidden member reaches left out of a 1x1 set at x=1.
    #[test]
    fn a_mark_is_clipped_to_each_layer_set_above_it() {
        let set = |width| {
            move |scene: &mut Scene| {
                let set = scene.get_mut("set/", 0, true).unwrap().unwrap();
                set.position = (1, 0);
                set.clip = (Some(1), Some(1));
                let member = scene.get_mut("set/member", 0, true).unwrap().unwrap();
                member.bitmap = Some(Bitmap::solid(width, 1, [0, 0, 0, 255]).unwrap());
                member.position = (-1, 0);
                member.visible = false;
            }
        };
        let colors = frames_with(set(2), |scene| set_opacity(scene, "set/member", 100));
        assert_eq!(colors, [PAIRED, FROM_X1]);
        let colors = frames_with(set(1), |scene| {
            set_opacity(scene, "set/member", 100);
            set_opacity(scene, "dot", 100);
        });
        assert_eq!(colors, [PAIRED, FROM_X1]);
    }

    // CGEND marks the layer before deleting it (0x43ad20), so its place is
    // redrawn.
    #[test]
    fn a_deleted_layer_redraws_its_old_place() {
        let colors = frames(|scene| scene.remove("dot", None));
        assert_eq!(colors, [PAIRED, FROM_X1]);
    }

    // A change of a set marks its visible members (0x425e84 through
    // 0x425f58), here one below the opaque layer.
    #[test]
    fn a_changed_layer_set_redraws_its_members_places() {
        let set = |scene: &mut Scene| {
            scene.get_mut("set/", 0, true).unwrap().unwrap().z = -1;
            let member = scene.get_mut("set/member", 0, true).unwrap().unwrap();
            member.bitmap = Some(Bitmap::solid(1, 1, [0, 0, 0, 255]).unwrap());
            member.position = (1, 0);
        };
        let colors = frames_with(set, |scene| set_opacity(scene, "set/", 100));
        assert_eq!(colors, [PAIRED, FROM_X1]);
    }

    // Reading a set as a mask leaves the workers' registers as the layers
    // below left them.
    #[test]
    fn a_layer_set_read_as_a_mask_leaves_the_workers_alone() {
        let workers = |masked| {
            let mut scene = scene();
            let set = scene.get_mut("mask/", 0, true).unwrap().unwrap();
            set.visible = false;
            let member = scene.get_mut("mask/member", 0, true).unwrap().unwrap();
            let pixels = Pixels::from_fn(2, 1, |_, _| Pixel([12, 90, 166, 88]));
            member.bitmap = Some(Bitmap::with_native_alpha(pixels, true));
            let fade = scene.get_mut("fade", 0, true).unwrap().unwrap();
            fade.bitmap = Some(Bitmap::solid(2, 1, [69, 184, 93, 255]).unwrap());
            fade.transition.mask = Some(("mask/".to_owned(), 0));
            fade.transition.progress = 128;
            fade.visible = masked;
            let mut presenter = Presenter::new(4);
            presenter.present(&scene, "", (2, 1)).unwrap();
            presenter.workers.iter().map(Cell::get).collect::<Vec<_>>()
        };
        let plain = workers(false);
        assert_ne!(plain[3], 0);
        assert_eq!(workers(true), plain);
    }

    // A layer set never covers what lies below it (Scene::covers), so
    // moving a member inside a clipped set redraws the layers below.
    #[test]
    fn a_change_inside_a_layer_set_redraws_the_layers_below_it() {
        let mut scene = Scene::default();
        scene.version = 555;
        scene.get_mut("back", 0, true).unwrap().unwrap().bitmap =
            Some(Bitmap::solid(8, 4, [200, 100, 50, 255]).unwrap());
        scene.get_mut("ui/", 0, true).unwrap().unwrap().clip = (Some(4), Some(4));
        scene.get_mut("ui/a", 0, true).unwrap().unwrap().bitmap =
            Some(Bitmap::solid(2, 2, [10, 20, 30, 255]).unwrap());
        let mut presenter = Presenter::new(4);
        presenter.present(&scene, "", (8, 4)).unwrap();
        scene.presented();
        scene.get_mut("ui/a", 0, false).unwrap().unwrap().position = (2, 2);
        presenter.present(&scene, "", (8, 4)).unwrap();
        let kept = presenter.canvas.as_ref().unwrap();
        assert_eq!(kept.get_pixel(0, 0).0[..3], [200, 100, 50]);
        assert_eq!(kept.get_pixel(2, 2).0[..3], [10, 20, 30]);
    }
}
