use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::Instant;

use yuris_core::vm::{Limits, Site, Stop, VisualCommand};
use yuris_host::{Transition, save_png};

use super::{Assets, Output, execute, parse_choices};
use crate::Result;
pub(super) mod graphics;
pub(super) mod partial;
mod text_window;
use graphics::Graphics;
pub(super) use graphics::draw_workers;
use partial::Partial;

enum Target {
    Title,
    Line(NonZeroUsize),
    Frame(NonZeroUsize),
}

pub(super) struct Options {
    target: Target,
    out: PathBuf,
    substitutes: BTreeMap<String, String>,
    pub(super) sound: Option<Partial>,
}

pub(crate) fn render(game: &Path, options: &[OsString]) -> Result<()> {
    let mut choices = None;
    let mut target = None;
    let mut out = None;
    let mut substitutes = BTreeMap::new();
    let mut sound = None;
    let mut options = options.iter();
    while let Some(option) = options.next() {
        let value = options
            .next()
            .ok_or_else(|| format!("missing value for {option:?}"))?;
        match option.to_str() {
            Some("--choices") => choices = Some(parse_choices(value.to_str().unwrap_or_default())?),
            Some("--at") => {
                let target_value = value.to_str().unwrap_or_default();
                let numbered = |prefix| {
                    target_value
                        .strip_prefix(prefix)
                        .and_then(|n| n.parse().ok())
                };
                target = Some(if target_value == "title" {
                    Target::Title
                } else if let Some(line) = numbered("line:") {
                    Target::Line(line)
                } else if let Some(frame) = numbered("frame:") {
                    Target::Frame(frame)
                } else {
                    return Err("--at requires title, line:N or frame:N with N > 0".into());
                });
            }
            Some("--out") => out = Some(PathBuf::from(value)),
            Some("--sound") => sound = Some(PathBuf::from(value)),
            Some("--font-substitute") => add_font_substitute(&mut substitutes, value)?,
            _ => return Err(format!("unknown render option {option:?}").into()),
        }
    }
    let target = target.ok_or("render requires --at title, line:N or frame:N")?;
    let mut limits = Limits::default();
    if let Target::Line(line) = target {
        limits.max_lines = line.checked_add(256).ok_or("line number is too large")?;
    }
    let out = out.ok_or("render requires --out <file.png>")?;
    let sound = sound.map(|sound| Partial::new(&sound, &out)).transpose()?;
    execute(
        game,
        limits,
        choices,
        false,
        Output::Capture(Options {
            target,
            out,
            substitutes,
            sound,
        }),
    )
}

pub(super) fn add_font_substitute(
    substitutes: &mut BTreeMap<String, String>,
    value: &std::ffi::OsStr,
) -> Result<()> {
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
    Ok(())
}

pub(super) struct Capture {
    options: Options,
    reached_title: bool,
    words: usize,
    pub(super) graphics: Graphics,
    start: Instant,
    title_waits: usize,
    title_layers: Option<Vec<LayerState>>,
    title_since: i64,
    title_checking: bool,
    title_settled: bool,
    frames: usize,
}

/// The layer attributes that decide whether the title picture has settled.
type LayerState = (
    String,
    i64,
    bool,
    u16,
    (i64, i64),
    i64,
    (Option<i64>, Option<i64>),
    Transition,
);

/// Frames a title may keep animating its layers before the render gives up.
const TITLE_SETTLE_FRAMES: usize = 512;

impl Capture {
    pub(super) fn oracle(dimensions: (i64, i64)) -> io::Result<Self> {
        let mut capture = Self::new(
            Options {
                target: Target::Frame(NonZeroUsize::MAX),
                out: PathBuf::new(),
                substitutes: BTreeMap::new(),
                sound: None,
            },
            dimensions,
        )?;
        // The recorded engine ran on this system.
        capture.graphics.fonts.use_system_names();
        Ok(capture)
    }

    pub(super) fn new(mut options: Options, dimensions: (i64, i64)) -> io::Result<Self> {
        Ok(Self {
            graphics: Graphics::new(dimensions, std::mem::take(&mut options.substitutes))?,
            options,
            reached_title: false,
            words: 0,
            start: Instant::now(),
            title_waits: 0,
            title_layers: None,
            title_since: 0,
            title_checking: false,
            title_settled: false,
            frames: 0,
        })
    }

    pub(super) fn script_version(&mut self, version: u32) {
        self.graphics.script_version(version);
    }

    fn title_state(&self) -> Vec<LayerState> {
        self.graphics
            .scene
            .layers()
            .map(|(name, number, layer)| {
                (
                    name.to_owned(),
                    number,
                    layer.visible,
                    layer.opacity,
                    layer.position,
                    layer.z,
                    layer.clip,
                    layer.transition.clone(),
                )
            })
            .collect()
    }

    fn completed_title_frame(&mut self, clock_ms: i64) {
        let layers = self.title_state();
        if self.title_layers.as_ref() == Some(&layers) {
            self.title_settled = clock_ms > self.title_since;
            return;
        }
        self.title_waits += 1;
        self.title_layers = Some(layers);
        self.title_since = clock_ms;
        self.title_settled = false;
    }

    /// Input may follow two equal completed scenes. A higher-Z input task
    /// cannot declare the title stable before this timestamp's animator runs.
    pub(super) fn title_input_ready(&mut self, clock_ms: i64) -> io::Result<bool> {
        if !self.title_checking {
            self.title_checking = true;
            self.title_settled = false;
            self.title_layers = None;
            self.title_waits = 0;
        }
        if self.title_waits > TITLE_SETTLE_FRAMES {
            return Err(io::Error::other(format!(
                "title layers kept changing for {TITLE_SETTLE_FRAMES} frames"
            )));
        }
        Ok(self.title_settled
            && clock_ms >= self.title_since
            && self.title_layers.as_ref() == Some(&self.title_state()))
    }

    pub(super) fn title_ready(&mut self) -> bool {
        self.reached_title = true;
        self.title_checking = false;
        matches!(self.options.target, Target::Title)
    }

    pub(super) fn headless_frame(&mut self, clock_ms: i64) -> io::Result<bool> {
        self.graphics
            .present(format_args!("the frame at {clock_ms} virtual ms"))?;
        if self.title_checking {
            self.completed_title_frame(clock_ms);
        }
        let Target::Frame(goal) = self.options.target else {
            return Ok(false);
        };
        self.frames += 1;
        if self.frames != goal.get() {
            return Ok(false);
        }
        let masked = self
            .graphics
            .scene
            .layers()
            .filter(|(_, _, layer)| {
                layer.visible
                    && layer.opacity > 0
                    && layer.transition.mask.is_some()
                    && (1..256).contains(&layer.transition.progress)
            })
            .count();
        eprintln!(
            "frame {} at {clock_ms} virtual ms, {masked} active mask transitions",
            self.frames
        );
        Ok(true)
    }

    pub(super) fn counts_frames(&self) -> bool {
        matches!(self.options.target, Target::Frame(_))
    }

    pub(super) fn line_ready(&self) -> bool {
        matches!(self.options.target, Target::Line(line) if self.words >= line.get())
    }

    pub(super) fn word(&mut self) {
        self.words += 1;
    }

    pub(super) fn visual(
        &mut self,
        site: Site,
        command: VisualCommand<'_>,
        assets: &mut Assets,
    ) -> io::Result<()> {
        self.graphics.command(site, &command, assets)
    }

    /// Answers `CGINFO` from the scene. A missing layer reads 0 in every
    /// field, as in the text host.
    pub(super) fn layer_query(&self, name: &[u8], number: i64, which: &[u8]) -> io::Result<i64> {
        self.graphics.layer_query(name, number, which)
    }

    pub(super) fn finish(mut self, stop: Stop) -> Result<()> {
        for (name, (site, count)) in std::mem::take(&mut self.graphics.stubs) {
            eprintln!("stubbed {name}: {count} (first at {site})");
        }
        let reached = match self.options.target {
            Target::Title => self.reached_title && stop == Stop::Choice,
            Target::Line(_) => self.line_ready() && stop == Stop::ClickWait,
            Target::Frame(goal) => {
                stop == Stop::Frame || stop == Stop::End && self.frames + 1 == goal.get()
            }
        };
        if !reached {
            let wait = match self.options.target {
                Target::Title => "the title menu",
                Target::Line(_) => "a click wait",
                Target::Frame(_) => "the requested virtual frame",
            };
            return Err(format!(
                "render target was not reached at {wait} ({stop:?}, {} dialogue records)",
                self.words
            )
            .into());
        }
        let start = Instant::now();
        let frame = self.graphics.draw()?;
        let draw = start.elapsed();
        save_png(&self.options.out, &frame)?;
        if self.graphics.version == 555 {
            eprintln!("555 drawing workers: {}", self.graphics.workers());
        }
        for (requested, installed, source) in self.graphics.fonts.resolved_faces {
            eprintln!("font resolved {requested:?} -> {installed:?} ({source})");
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title_capture() -> Capture {
        capture_to(PathBuf::new(), BTreeMap::new())
    }

    fn capture_to(out: PathBuf, substitutes: BTreeMap<String, String>) -> Capture {
        let options = Options {
            target: Target::Title,
            out,
            substitutes,
            sound: None,
        };
        Capture::new(options, (64, 48)).unwrap()
    }

    #[test]
    fn a_frame_without_text_needs_no_font() {
        let out = std::env::temp_dir().join(format!("yuris-no-text-{}.png", std::process::id()));
        let missing = BTreeMap::from([("MS Gothic".to_owned(), "No Such Face".to_owned())]);
        let mut capture = capture_to(out.clone(), missing);
        assert!(capture.title_ready());
        let result = capture.finish(Stop::Choice);
        let written = out.is_file();
        let _ = std::fs::remove_file(&out);
        result.unwrap();
        assert!(written);
    }

    fn set_opacity(capture: &mut Capture, opacity: u16) {
        let scene = &mut capture.graphics.scene;
        scene.get_mut("logo", 0, true).unwrap().unwrap().opacity = opacity;
    }

    #[test]
    fn title_readiness_waits_for_the_lower_z_animators_completed_frame() {
        let mut capture = title_capture();
        set_opacity(&mut capture, 256);
        assert!(!capture.title_input_ready(0).unwrap());
        assert!(!capture.headless_frame(0).unwrap());
        // The higher-Z input task runs before this timestamp's animator.
        assert!(!capture.title_input_ready(250).unwrap());
        set_opacity(&mut capture, 250);
        assert!(!capture.headless_frame(250).unwrap());
        assert!(!capture.title_input_ready(500).unwrap());
        set_opacity(&mut capture, 0);
        assert!(!capture.headless_frame(500).unwrap());
        assert!(!capture.title_input_ready(750).unwrap());
        assert!(!capture.headless_frame(750).unwrap());
        assert!(capture.title_input_ready(1000).unwrap());
    }

    #[test]
    fn title_waits_until_no_layer_changes_for_a_frame() {
        let mut capture = title_capture();
        set_opacity(&mut capture, 256);
        assert!(!capture.title_input_ready(0).unwrap());
        assert!(!capture.headless_frame(0).unwrap());
        set_opacity(&mut capture, 250);
        assert!(!capture.headless_frame(250).unwrap());
        assert!(!capture.title_input_ready(250).unwrap());
        // Another task at the same clock: no frame has passed yet.
        assert!(!capture.title_input_ready(250).unwrap());
        assert!(!capture.headless_frame(500).unwrap());
        assert!(capture.title_input_ready(500).unwrap());
    }

    #[test]
    fn cginfo_reads_the_scene_and_a_missing_layer_as_zero() {
        let mut capture = title_capture();
        set_opacity(&mut capture, 100);
        assert_eq!(capture.layer_query(b"LOGO", 0, b"A").unwrap(), 100);
        assert_eq!(capture.layer_query(b"LOGO", 0, b"EXIST").unwrap(), 1);
        for field in [b"EXIST".as_slice(), b"X", b"SX", b"A", b"LINT2"] {
            assert_eq!(capture.layer_query(b"MISSING", 0, field).unwrap(), 0);
        }
        assert!(capture.layer_query(b"LOGO", 0, b"WIDTH").is_err());
    }

    #[test]
    fn title_settlement_counts_progress_changes_even_at_fixed_opacity() {
        let mut capture = title_capture();
        set_opacity(&mut capture, 256);
        assert!(!capture.title_input_ready(0).unwrap());
        assert!(!capture.headless_frame(0).unwrap());
        let layer = capture
            .graphics
            .scene
            .get_mut("logo", 0, false)
            .unwrap()
            .unwrap();
        layer.transition.mask = Some(("mask".to_owned(), 0));
        layer.transition.progress = 128;
        assert!(!capture.headless_frame(250).unwrap());
        assert!(!capture.title_input_ready(250).unwrap());
        assert!(!capture.headless_frame(500).unwrap());
        assert!(capture.title_input_ready(500).unwrap());
    }

    #[test]
    fn the_round_in_which_the_script_ends_is_the_last_frame() {
        let finish = |goal, rounds, stop| {
            let out = std::env::temp_dir().join(format!("yuris-last-{}.png", std::process::id()));
            let mut capture = capture_to(out.clone(), BTreeMap::new());
            capture.options.target = Target::Frame(NonZeroUsize::new(goal).unwrap());
            for clock in 0..rounds {
                assert!(!capture.headless_frame(clock).unwrap());
            }
            let reached = capture.finish(stop).is_ok();
            let _ = std::fs::remove_file(out);
            reached
        };
        assert!(finish(1, 0, Stop::End));
        assert!(finish(3, 2, Stop::End));
        assert!(!finish(4, 2, Stop::End));
        for stop in [Stop::Choice, Stop::LineLimit, Stop::ClickWait, Stop::Closed] {
            assert!(!finish(3, 2, stop), "{stop:?}");
        }
    }

    #[test]
    fn title_that_never_settles_is_an_error() {
        let mut capture = title_capture();
        assert!(!capture.title_input_ready(0).unwrap());
        for frame in 0..TITLE_SETTLE_FRAMES {
            set_opacity(&mut capture, (frame % 2) as u16);
            assert!(!capture.headless_frame(frame as i64).unwrap());
            assert!(!capture.title_input_ready(frame as i64).unwrap());
        }
        set_opacity(&mut capture, 7);
        assert!(!capture.headless_frame(TITLE_SETTLE_FRAMES as i64).unwrap());
        let error = capture.title_input_ready(-1).unwrap_err();
        assert!(error.to_string().contains("kept changing"), "{error}");
    }
}
