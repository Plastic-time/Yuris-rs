use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::Instant;

use yuris_core::vm::{Limits, Site, Stop, VisualCommand};
use yuris_host::{Bitmap, Layer, save_png};

use super::{Assets, execute, parse_choices};
use crate::Result;
mod graphics;
use graphics::{Graphics, decode_text};

enum Target {
    Title,
    Line(NonZeroUsize),
}

pub(super) struct Options {
    target: Target,
    out: PathBuf,
    substitutes: BTreeMap<String, String>,
}

pub(crate) fn render(game: &Path, options: &[OsString]) -> Result<()> {
    let mut choices = None;
    let mut target = None;
    let mut out = None;
    let mut substitutes = BTreeMap::new();
    let mut options = options.iter();
    while let Some(option) = options.next() {
        let value = options
            .next()
            .ok_or_else(|| format!("missing value for {option:?}"))?;
        match option.to_str() {
            Some("--choices") => choices = Some(parse_choices(value.to_str().unwrap_or_default())?),
            Some("--at") => {
                target = Some(match value.to_str() {
                    Some("title") => Target::Title,
                    Some(line) => Target::Line(
                        line.strip_prefix("line:")
                            .and_then(|s| s.parse().ok())
                            .ok_or("--at requires title or line:N with N > 0")?,
                    ),
                    None => return Err("--at requires title or line:N with N > 0".into()),
                });
            }
            Some("--out") => out = Some(PathBuf::from(value)),
            Some("--font-substitute") => {
                let (requested, installed) = value
                    .to_str()
                    .and_then(|s| s.split_once('='))
                    .filter(|(a, b)| !a.trim().is_empty() && !b.trim().is_empty())
                    .ok_or("--font-substitute requires requested=installed")?;
                if substitutes
                    .insert(requested.to_owned(), installed.to_owned())
                    .is_some()
                {
                    return Err(format!("duplicate substitute for font {requested:?}").into());
                }
            }
            _ => return Err(format!("unknown render option {option:?}").into()),
        }
    }
    let target = target.ok_or("render requires --at title or --at line:N")?;
    let mut limits = Limits::default();
    if let Target::Line(line) = target {
        limits.max_lines = line.checked_add(256).ok_or("line number is too large")?;
    }
    let out = out.ok_or("render requires --out <file.png>")?;
    execute(
        game,
        limits,
        choices,
        false,
        Some(Options {
            target,
            out,
            substitutes,
        }),
    )
}

pub(super) struct Capture {
    options: Options,
    reached_title: bool,
    words: usize,
    graphics: Graphics,
    message: Option<String>,
    dialogue_draws_before: usize,
    start: Instant,
    title_waits: usize,
}

impl Capture {
    pub(super) fn new(mut options: Options, dimensions: (i64, i64)) -> io::Result<Self> {
        Ok(Self {
            graphics: Graphics::new(dimensions, std::mem::take(&mut options.substitutes))?,
            options,
            reached_title: false,
            words: 0,
            message: None,
            dialogue_draws_before: 0,
            start: Instant::now(),
            title_waits: 0,
        })
    }

    pub(super) fn script_version(&mut self, version: u32) {
        self.graphics.version = version;
    }

    pub(super) fn title_input_ready(&mut self) -> io::Result<bool> {
        let fading = self.graphics.scene.layers().any(|(name, _, layer)| {
            name.contains("es.title.tip.fade") && layer.visible && layer.opacity > 0
        });
        if fading {
            self.title_waits += 1;
            if self.title_waits > 512 {
                return Err(io::Error::other("scripted title fade never cleared"));
            }
        }
        Ok(!fading)
    }

    pub(super) fn title_ready(&mut self) -> bool {
        self.reached_title = true;
        matches!(self.options.target, Target::Title)
    }

    pub(super) fn line_ready(&self) -> bool {
        matches!(self.options.target, Target::Line(line) if self.words >= line.get())
    }

    pub(super) fn word(&mut self, text: &[u8]) -> io::Result<()> {
        self.words += 1;
        if matches!(self.options.target, Target::Line(line) if self.words == line.get()) {
            self.message = Some(decode_text(text)?.into_owned());
            self.dialogue_draws_before = self.graphics.dialogue_draws;
        }
        Ok(())
    }

    pub(super) fn visual(
        &mut self,
        site: Site,
        command: VisualCommand<'_>,
        assets: &mut Assets,
    ) -> io::Result<()> {
        self.graphics.command(site, &command, assets)
    }

    pub(super) fn layer_query(
        &self,
        name: &[u8],
        number: i64,
        which: &[u8],
    ) -> io::Result<Option<i64>> {
        let id = graphics::id(name)?;
        let (id, alias) = self
            .graphics
            .layer_key(&id, (number != 0).then_some(number));
        let Some(layer) = self.graphics.scene.get(id, alias.unwrap_or_default()) else {
            return Ok(None);
        };
        let size = layer
            .bitmap
            .as_ref()
            .map(|image| image.size())
            .unwrap_or(self.graphics.size);
        Ok(Some(match which {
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
            _ => return Ok(None),
        }))
    }

    pub(super) fn finish(mut self, stop: Stop) -> Result<()> {
        if !(matches!(self.options.target, Target::Title) && self.reached_title
            || self.line_ready())
        {
            return Err(format!(
                "render target was not reached ({stop:?}, {} dialogue records)",
                self.words
            )
            .into());
        }
        if self.graphics.resolved_faces.is_empty() {
            self.graphics.resolve_face()?;
        }
        let start = Instant::now();
        if let Some(text) = self.message.take()
            && (self.graphics.dialogue_draws == self.dialogue_draws_before
                || !self.graphics.has_visible_dialogue())
        {
            self.draw_unhandled_word(&text)?;
        }
        let frame = self.graphics.draw()?;
        let draw = start.elapsed();
        save_png(&self.options.out, &frame)?;
        for (requested, installed, source) in self.graphics.resolved_faces {
            eprintln!("font resolved {requested:?} -> {installed:?} ({source})");
        }
        for (name, (site, count)) in self.graphics.stubs {
            eprintln!("stubbed {name}: {count} (first at {site})");
        }
        eprintln!(
            "rendered {}x{} in {:.1} ms, {:.1} ms including VM and PNG",
            frame.width(),
            frame.height(),
            draw.as_secs_f64() * 1000.0,
            self.start.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    fn draw_unhandled_word(&mut self, text: &str) -> io::Result<()> {
        let graphics = &mut self.graphics;
        let layers = graphics.scene.layers();
        // E-ris prepares window, backing and text-space images as separate
        // draws. A numbered button and a named button can refer to the same
        // asset; choose the active off-state surface by its CG properties.
        let role = |source: &str| {
            let base = source.rsplit('/').next().unwrap_or(source);
            if base.contains("meswindow") && base.contains("txspace") {
                3
            } else if base.contains("meswindow") && base.contains("back")
                || base == "tip_novel_back"
            {
                2
            } else if (base.contains("meswindow") || matches!(base, "mes_window" | "tip_novel_1"))
                && !base.contains("mask")
            {
                1
            } else {
                0
            }
        };
        let mut selected: [Option<(String, i64, Layer)>; 3] = [None, None, None];
        for (id, number, layer) in layers {
            let Some(source) = &layer.source else {
                continue;
            };
            let kind = role(source);
            if kind == 0 || layer.bitmap.is_none() || id.contains(".na") {
                continue;
            }
            let pos = layer.position;
            let (w, h) = layer.bitmap.as_ref().map(|b| b.size()).unwrap_or_default();
            if w <= 1 || h <= 1 || pos.0 >= graphics.size.0 || pos.1 >= graphics.size.1 {
                continue;
            }
            let slot = &mut selected[kind - 1];
            if slot.as_ref().is_none_or(|(_, _, old)| {
                (layer.visible, layer.opacity != 0, layer.z, pos.1)
                    > (old.visible, old.opacity != 0, old.z, old.position.1)
            }) {
                *slot = Some((id.to_owned(), number, layer.clone()));
            }
        }
        let text_box = selected[2]
            .as_ref()
            .or(selected[0].as_ref())
            .or(selected[1].as_ref())
            .ok_or_else(|| io::Error::other("could not find a scripted dialogue window"))?;
        let position = text_box.2.position;
        let (width, height) = text_box
            .2
            .bitmap
            .as_ref()
            .map(|b| b.size())
            .unwrap_or_default();
        let mut overlay = Bitmap::solid(width, height, [0; 4])?;
        let mut style = graphics.style.clone();
        style.compose = true;
        let inset = (style.width.max(1), style.height.max(1) / 2);
        let bitmap = overlay.pixels_mut()?;
        let mut shadow = style.clone();
        shadow.color = [0; 3];
        shadow.color2 = [0; 3];
        graphics
            .fonts
            .draw(bitmap, text, (inset.0 + 1, inset.1 + 1), &shadow)?;
        graphics.fonts.draw(bitmap, text, inset, &style)?;
        for (id, number, mut layer) in selected.into_iter().flatten() {
            layer.visible = true;
            if layer.opacity == 0 {
                layer.opacity = 256;
            }
            graphics.scene.put(&id, number, layer)?;
        }
        let layer = graphics
            .scene
            .get_mut("#preview-word", 0, true)?
            .ok_or_else(|| io::Error::other("dialogue draw layer could not be allocated"))?;
        layer.position = position;
        layer.z = i64::MAX;
        layer.bitmap = Some(overlay);
        eprintln!("dialogue preview used the script's text layer geometry");
        Ok(())
    }
}
