//! Offline input rounds and stopped WAIT observations. No window or audio device.
mod inputs;
mod manifest;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use super::{Output, execute, render::graphics::Graphics};
use crate::Result;
use inputs::{Files as InputFiles, Tick, bounded_file};
use manifest::{Field, Manifest};
use yuris_core::vm::{
    INPUT_KEYS, InputFrame, Limits, SoundOutput, Time, VariableView, WaitCheckpoint,
};
use yuris_core::vm::{VisualCommand, VisualResult};

pub(super) struct Session {
    pub seed: u32,
    pub caption: Vec<u8>,
    ticks: Vec<Tick>,
    frame: usize,
    out: PathBuf,
    visit: u64,
    target_visit: u64,
    points: usize,
    sound: io::BufWriter<File>,
    repeated_advance: Option<(usize, i64, u64)>,
    sound_rows: usize,
    environment: std::collections::BTreeMap<usize, [i64; 8]>,
    window_states: std::collections::BTreeMap<usize, [i64; 6]>,
    window_activity: std::collections::BTreeMap<usize, i64>,
    display_size: (i64, i64),
    manifest: Manifest,
    pub config: Option<Vec<u8>>,
    #[cfg(windows)]
    pub(super) save_engine: Option<PathBuf>,
    trace_input: bool,
    capture_rounds: std::collections::BTreeSet<usize>,
    complete_checkpoint_round: bool,
    pending_point: Option<PendingPoint>,
    input_files: Option<InputFiles>,
    commands: Box<dyn BufRead>,
    /// The drawing workers of a 555 game, for result.txt.
    pub(super) draw_workers: Option<usize>,
}

struct PendingPoint {
    number: usize,
    frame: usize,
    visit: u64,
    game_ms: i64,
}

#[derive(Debug)]
struct Options {
    input: PathBuf,
    out: PathBuf,
    environment: PathBuf,
    manifest: PathBuf,
    config: Option<PathBuf>,
    #[cfg(windows)]
    save_engine: Option<PathBuf>,
    window_states: Option<PathBuf>,
    window_activity: Option<PathBuf>,
    seed: u32,
    visit: u64,
    trace_input: bool,
    capture_rounds: Option<PathBuf>,
    complete_checkpoint_round: bool,
}

fn options(options: &[OsString]) -> Result<Options> {
    let (mut input, mut out, mut seed, mut visit, mut environment, mut manifest, mut config) =
        (None, None, None, None, None, None, None);
    let mut trace_input = false;
    let mut window_states = None;
    let mut window_activity = None;
    let mut capture_rounds = None;
    let mut complete_checkpoint_round = false;
    let mut save_engine = None;
    let mut seen = std::collections::HashSet::new();
    let mut options = options.iter();
    while let Some(option) = options.next() {
        if !seen.insert(option) {
            return Err(format!("duplicate oracle option {option:?}").into());
        }
        if option == "--trace-input" {
            trace_input = true;
            continue;
        }
        if option == "--complete-checkpoint-round" {
            complete_checkpoint_round = true;
            continue;
        }
        let value = options.next().ok_or("oracle option requires a value")?;
        match option.to_str() {
            Some("--script") => input = Some(PathBuf::from(value)),
            Some("--out") => out = Some(PathBuf::from(value)),
            Some("--environment") => environment = Some(PathBuf::from(value)),
            Some("--manifest") => manifest = Some(PathBuf::from(value)),
            Some("--config") => config = Some(PathBuf::from(value)),
            Some("--save-engine") => save_engine = Some(PathBuf::from(value)),
            Some("--window-states") => window_states = Some(PathBuf::from(value)),
            Some("--window-activity") => window_activity = Some(PathBuf::from(value)),
            Some("--capture-rounds") => capture_rounds = Some(PathBuf::from(value)),
            Some("--seed") => seed = Some(value.to_str().ok_or("invalid seed")?.parse()?),
            Some("--visit") => visit = Some(value.to_str().ok_or("invalid visit")?.parse::<u64>()?),
            _ => return Err(format!("unknown oracle option {option:?}").into()),
        }
    }
    #[cfg(not(windows))]
    if save_engine.is_some() {
        return Err("oracle --save-engine requires Windows".into());
    }
    Ok(Options {
        input: input.ok_or("oracle requires --script")?,
        out: out.ok_or("oracle requires --out")?,
        environment: environment.ok_or("oracle requires --environment")?,
        manifest: manifest.ok_or("oracle requires --manifest")?,
        config,
        #[cfg(windows)]
        save_engine,
        window_states,
        window_activity,
        seed: seed.ok_or("oracle requires the original startup --seed")?,
        visit: visit
            .filter(|&visit| visit > 0)
            .ok_or("oracle requires the native --visit > 0")?,
        trace_input,
        capture_rounds,
        complete_checkpoint_round,
    })
}

pub(crate) fn run(game: &Path, args: &[OsString]) -> Result<()> {
    let options = options(args)?;
    let manifest = manifest::parse(&bounded_file(&options.manifest, 64 * 1024)?)?;
    let config = options
        .config
        .as_deref()
        .map(|path| bounded_file(path, 8 * 1024 * 1024))
        .transpose()?;
    let files = InputFiles {
        ticks: options.input,
        environment: options.environment,
        window_states: options.window_states,
        window_activity: options.window_activity,
    };
    let observed = inputs::load(&files)?;
    let capture_rounds = options
        .capture_rounds
        .as_deref()
        .map(|path| {
            let bytes = bounded_file(path, 4096)?;
            parse_capture_rounds(&bytes, observed.ticks.len())
        })
        .transpose()?
        .unwrap_or_default();
    let out = options.out;
    fs::create_dir(&out)?;
    let sound = io::BufWriter::new(File::create_new(out.join("sound.tsv"))?);
    execute(
        game,
        Limits::default(),
        None,
        false,
        Output::Oracle(Box::new(Session {
            seed: options.seed,
            caption: Vec::new(),
            ticks: observed.ticks,
            frame: 0,
            out,
            visit: 0,
            target_visit: options.visit,
            points: 0,
            sound,
            repeated_advance: None,
            sound_rows: 0,
            environment: observed.environment,
            window_states: observed.window_states,
            window_activity: observed.window_activity,
            display_size: observed.display_size,
            manifest,
            config,
            #[cfg(windows)]
            save_engine: options.save_engine,
            trace_input: options.trace_input,
            capture_rounds,
            complete_checkpoint_round: options.complete_checkpoint_round,
            pending_point: None,
            input_files: Some(files),
            commands: Box::new(BufReader::new(io::stdin())),
            draw_workers: None,
        })),
    )
}

fn parse_capture_rounds(
    bytes: &[u8],
    last: usize,
) -> io::Result<std::collections::BTreeSet<usize>> {
    let text = std::str::from_utf8(bytes).map_err(io::Error::other)?;
    let mut rounds = std::collections::BTreeSet::new();
    let mut previous = 0;
    for line in text.lines() {
        let round = line.parse::<usize>().map_err(io::Error::other)?;
        if round <= previous || round > last || rounds.len() == 200 {
            return Err(io::Error::other(
                "oracle capture rounds must increase within the input timeline, at most 200",
            ));
        }
        rounds.insert(round);
        previous = round;
    }
    if rounds.is_empty() {
        return Err(io::Error::other("oracle capture rounds are empty"));
    }
    Ok(rounds)
}

impl Session {
    /// The rounds consumed so far, which number the frame being presented.
    pub(super) fn round(&self) -> usize {
        self.frame
    }

    /// Saves the frame that the caller has just presented, if this round is
    /// one to capture.
    pub(super) fn capture_round(&mut self, graphics: Option<&Graphics>) -> io::Result<()> {
        if !self.capture_rounds.contains(&self.frame) {
            return Ok(());
        }
        let graphics = graphics.ok_or_else(|| io::Error::other("oracle round has no canvas"))?;
        let (width, height) = graphics.size;
        width
            .checked_mul(height)
            .and_then(|count| count.checked_mul(4))
            .filter(|&bytes| width > 0 && height > 0 && bytes <= 64 * 1024 * 1024)
            .ok_or_else(|| io::Error::other("oracle round canvas exceeds 64 MiB"))?;
        let image = graphics.shown()?;
        let rounds = self.out.join("rounds");
        fs::create_dir_all(&rounds)?;
        let out = rounds.join(format!("round-{:06}", self.frame));
        fs::create_dir(&out)?;
        fs::write(out.join("rgba.bin"), image.as_raw())?;
        yuris_host::save_png(&out.join("frame.png"), &image)?;
        fs::write(
            out.join("phase.tsv"),
            format!(
                "{}\t{}\tafter_all_task_passes_before_next_input\t{width}\t{height}\n",
                self.frame,
                self.time().game_ms
            ),
        )?;
        self.capture_rounds.remove(&self.frame);
        Ok(())
    }

    fn refresh_inputs(&mut self) -> io::Result<()> {
        let Some(files) = &self.input_files else {
            return Ok(());
        };
        let next = inputs::load(files)?;
        next.validate_refresh(
            &self.ticks,
            &self.environment,
            &self.window_states,
            &self.window_activity,
            self.frame,
        )?;
        if next.display_size != self.display_size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "oracle display dimensions changed between checkpoints",
            ));
        }
        self.ticks = next.ticks;
        self.environment = next.environment;
        self.window_states = next.window_states;
        self.window_activity = next.window_activity;
        Ok(())
    }

    pub(super) fn visual(&mut self, command: &VisualCommand<'_>) -> io::Result<()> {
        use super::render::graphics::{int, raw};
        if command.name == b"WINDOW" {
            if int(command, b"NO").unwrap_or(0) != 0 {
                return Err(io::Error::other(
                    "oracle secondary windows are not established",
                ));
            }
            if let Some(caption) = raw(command, b"CAPTION") {
                self.caption = caption.to_vec();
            }
            if [b"FULLSCREEN".as_slice(), b"MAXIMIZE"]
                .iter()
                .any(|name| int(command, name).is_some_and(|value| value != 0))
            {
                return Err(io::Error::other(
                    "oracle requires a windowed non-maximized environment",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn query(
        &self,
        command: &VisualCommand<'_>,
        graphics: &Graphics,
    ) -> io::Result<Option<VisualResult>> {
        use super::render::graphics::int;
        if command.name == b"WINDOWINFO" {
            let number = int(command, b"NO").unwrap_or(0);
            if !(0..4).contains(&number) {
                return Err(io::Error::other("oracle window number outside 0..4"));
            }
            let state = self
                .window_states
                .get(&self.frame)
                .ok_or_else(|| io::Error::other("no measured window state for this input tick"))?;
            if state[2 + number as usize] == -1 {
                if command.operand(b"CAPTION").is_some() {
                    return Ok(Some(VisualResult::Text(Vec::new())));
                }
                if [
                    b"EXIST".as_slice(),
                    b"A",
                    b"E",
                    b"ACTIVE",
                    b"X",
                    b"Y",
                    b"Z",
                    b"SX",
                    b"SY",
                    b"WSX",
                    b"WSY",
                    b"DISPLAYNO",
                    b"FULLSCREEN",
                    b"FULLSCREEN2",
                    b"MINIMIZE",
                    b"MAXMODE",
                    b"MINMODE",
                    b"CLOSEMODE",
                ]
                .iter()
                .any(|name| command.operand(name).is_some())
                {
                    return Ok(Some(VisualResult::Integer(0)));
                }
                return Err(io::Error::other(
                    "unknown selector for an observed missing window",
                ));
            }
            if number != 0 {
                return Err(io::Error::other(
                    "no measured environment for this secondary window",
                ));
            }
            if command.operand(b"ACTIVE").is_some()
                && self
                    .input_files
                    .as_ref()
                    .is_some_and(|files| files.window_activity.is_some())
            {
                if [b"EXIST".as_slice(), b"A", b"E"]
                    .iter()
                    .any(|name| command.operand(name).is_some())
                {
                    return Err(io::Error::other(
                        "oracle WINDOWINFO selector before ACTIVE is not modeled",
                    ));
                }
                let active = self.window_activity.get(&self.frame).ok_or_else(|| {
                    io::Error::other("no measured main-window activity for this input tick")
                })?;
                return Ok(Some(VisualResult::Integer(*active)));
            }
            if command.operand(b"SX").is_some() {
                return Ok(Some(VisualResult::Integer(graphics.size.0)));
            }
            if command.operand(b"SY").is_some() {
                return Ok(Some(VisualResult::Integer(graphics.size.1)));
            }
            if command.operand(b"CAPTION").is_some() {
                return Ok(Some(VisualResult::Text(self.caption.clone())));
            }
            if command.operand(b"FULLSCREEN").is_some() || command.operand(b"FULLSCREEN2").is_some()
            {
                let state = self.window_states.get(&self.frame).ok_or_else(|| {
                    io::Error::other("oracle fullscreen state has not been measured for this tick")
                })?;
                return Ok(Some(VisualResult::Integer(
                    state[usize::from(command.operand(b"FULLSCREEN").is_none())],
                )));
            }
            let environment = self.environment.get(&self.frame).ok_or_else(|| {
                io::Error::other("no measured window environment for this input tick")
            })?;
            for (name, index) in [
                (b"X".as_slice(), 0),
                (b"Y", 1),
                (b"WSX", 2),
                (b"WSY", 3),
                (b"DISPLAYNO", 4),
            ] {
                if command.operand(name).is_some() {
                    return Ok(Some(VisualResult::Integer(environment[index])));
                }
            }
            return Err(io::Error::other(
                "oracle WINDOWINFO selector needs an explicit environment model",
            ));
        }
        if command.name == b"CGINFO"
            && (command.operand(b"ONMOUSE").is_some() || command.operand(b"ONMOUSE2").is_some())
        {
            let tick = self
                .frame
                .checked_sub(1)
                .and_then(|index| self.ticks.get(index))
                .ok_or_else(|| io::Error::other("CGINFO preceded the first input tick"))?;
            return graphics.hit_main(command, (tick.x, tick.y)).map(Some);
        }
        Ok(None)
    }

    pub(super) fn time(&self) -> Time {
        let ms = self
            .frame
            .checked_sub(1)
            .map_or(0, |index| self.ticks[index].ms);
        Time {
            elapsed_ms: ms,
            game_ms: ms,
            system_ms: ms,
        }
    }

    pub(super) fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
        if self.pending_point.is_some() {
            return Err(io::Error::other(
                "oracle cannot consume input before completing the selected round",
            ));
        }
        let Some(tick) = self.ticks.get(self.frame) else {
            return Ok(None);
        };
        let pressed = tick.left && (self.frame == 0 || !self.ticks[self.frame - 1].left);
        let (x, y, left) = (tick.x, tick.y, tick.left);
        self.frame += 1;
        if self.trace_input {
            use std::fs::OpenOptions;
            writeln!(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.out.join("input-consumption.tsv"))?,
                "{}\t{}\t{x}\t{y}\t{}",
                self.frame,
                self.time().game_ms,
                u8::from(left)
            )?;
        }
        let mut keys = [false; INPUT_KEYS];
        keys[1] = left;
        Ok(Some(InputFrame {
            time: self.time(),
            display_size: self.display_size,
            cursors: [(x, y, true); 4],
            keys,
            key_pressed: None,
            mouse_pressed: pressed.then_some(1),
            close_requested: false,
            maximize_requested: None,
            minimize_requested: None,
        }))
    }

    pub(super) fn sound(&mut self, event: SoundOutput<'_>) -> io::Result<()> {
        if let SoundOutput::Advance { audio_ms } = event {
            if let Some((frame, ms, count)) = &mut self.repeated_advance
                && (*frame, *ms) == (self.frame, audio_ms)
            {
                *count = count
                    .checked_add(1)
                    .ok_or_else(|| io::Error::other("sound count overflow"))?;
                return Ok(());
            }
            self.flush_sound()?;
            self.repeated_advance = Some((self.frame, audio_ms, 1));
            return Ok(());
        }
        self.flush_sound()?;
        self.sound_rows += 1;
        if self.sound_rows > 1_000_000 {
            return Err(io::Error::other("oracle sound row limit reached"));
        }
        writeln!(
            self.sound,
            "{}\t{}\t{event:?}",
            self.frame,
            self.time().game_ms
        )
    }

    fn flush_sound(&mut self) -> io::Result<()> {
        if let Some((frame, ms, count)) = self.repeated_advance.take() {
            self.sound_rows += 1;
            if self.sound_rows > 1_000_000 {
                return Err(io::Error::other("oracle sound row limit reached"));
            }
            writeln!(
                self.sound,
                "{frame}\t{ms}\tAdvance {{ audio_ms: {ms} }}\tcount={count}"
            )?;
        }
        Ok(())
    }

    pub(super) fn checkpoint(
        &mut self,
        point: WaitCheckpoint,
        variables: &dyn VariableView,
        graphics: &Graphics,
    ) -> io::Result<bool> {
        let target = &self.manifest.wait;
        if (point.site.script, point.index, point.site.offset)
            != (target.script, target.index, target.offset)
        {
            return Ok(true);
        }
        self.visit = self
            .visit
            .checked_add(1)
            .ok_or_else(|| io::Error::other("oracle visit count overflow"))?;
        {
            use std::fs::OpenOptions;
            writeln!(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.out.join("wait-visits.tsv"))?,
                "{}\t{}\t{}",
                self.visit,
                self.frame,
                point.game_ms
            )?;
        }
        if self.visit != self.target_visit {
            return Ok(true);
        }
        if self.complete_checkpoint_round && (self.frame == 0 || self.pending_point.is_some()) {
            return Err(io::Error::other(
                "completed checkpoint needs one consumed input round and no pending point",
            ));
        }
        self.points += 1;
        let out = self.out.join(format!("point-{:04}", self.points));
        fs::create_dir(&out)?;
        fs::write(
            out.join("point.tsv"),
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                point.site.script,
                point.index,
                point.site.offset,
                self.visit,
                self.frame,
                point.game_ms
            ),
        )?;
        let mut fields = File::create_new(out.join("fields.tsv"))?;
        for field in &self.manifest.fields {
            match *field {
                Field::Integer { script, slot } => {
                    writeln!(
                        fields,
                        "{slot}\t1\t{}",
                        variables.integer(script, slot, &[])?
                    )?;
                }
                Field::Bytes {
                    script,
                    slot,
                    max_bytes,
                } => {
                    let bytes = variables.bytes(script, slot, &[], max_bytes)?;
                    let end = bytes
                        .iter()
                        .position(|&byte| byte == 0)
                        .unwrap_or(bytes.len());
                    fs::write(out.join(format!("slot-{slot}-raw.bin")), &bytes)?;
                    fs::write(out.join(format!("slot-{slot}.bin")), &bytes[..end])?;
                    writeln!(fields, "{slot}\t3\t{end}")?;
                }
                Field::Matrix {
                    script,
                    slot,
                    rows,
                    columns,
                } => {
                    let mut matrix = io::BufWriter::new(File::create_new(
                        out.join(format!("slot-{slot}-i64le.bin")),
                    )?);
                    for i in 0..rows {
                        for j in 0..columns {
                            matrix.write_all(
                                &variables
                                    .integer(script, slot, &[i64::from(i), i64::from(j)])?
                                    .to_le_bytes(),
                            )?;
                        }
                    }
                    matrix.flush()?;
                }
            }
        }
        let mut layers = File::create_new(out.join("layers.tsv"))?;
        for (name, number, layer) in graphics.scene.layers() {
            writeln!(
                layers,
                "{name:?}\t{number}\t{:?}\t{}\t{}\t{}\t{:?}\t{:?}\t{:?}\t{:?}",
                layer.position,
                layer.opacity,
                layer.visible,
                layer.z,
                layer.clip,
                layer.transition,
                layer.transform,
                layer.bitmap.as_ref().map(|bitmap| bitmap.size())
            )?;
        }
        let image = graphics.draw()?;
        fs::write(out.join("rgba.bin"), image.as_raw())?;
        yuris_host::save_png(&out.join("frame.png"), &image)?;
        self.flush_sound()?;
        self.sound.flush()?;
        fs::copy(
            self.out.join("sound.tsv"),
            out.join("sound-through-point.tsv"),
        )?;
        if self.complete_checkpoint_round {
            self.pending_point = Some(PendingPoint {
                number: self.points,
                frame: self.frame,
                visit: self.visit,
                game_ms: point.game_ms,
            });
            return Ok(true);
        }
        self.control()
    }

    /// Called after all passes have run and `present` has ended, before input.
    /// The WAIT state and its original image stay untouched in the point folder.
    pub(super) fn complete_round_point(&mut self, graphics: Option<&Graphics>) -> io::Result<bool> {
        let Some(pending) = &self.pending_point else {
            return Ok(true);
        };
        if pending.frame != self.frame {
            return Err(io::Error::other(
                "selected oracle input round changed before completion",
            ));
        }
        let graphics = graphics.ok_or_else(|| io::Error::other("completed point has no canvas"))?;
        let (width, height) = graphics.size;
        width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(4))
            .filter(|&bytes| width > 0 && height > 0 && bytes <= 64 * 1024 * 1024)
            .ok_or_else(|| io::Error::other("completed point canvas exceeds 64 MiB"))?;
        let image = graphics.shown()?;
        let out = self.out.join(format!("point-{:04}", pending.number));
        fs::write(out.join("completed-rgba.bin"), image.as_raw())?;
        yuris_host::save_png(&out.join("completed-frame.png"), &image)?;
        fs::write(
            out.join("pixel-phase.tsv"),
            format!(
                "state\t{}\t{}\t{}\tbefore_wait_operands\npixels\t{}\t{}\tafter_all_task_passes_before_next_input\t{width}\t{height}\ndrained_wait_visit\t{}\n",
                pending.visit,
                pending.frame,
                pending.game_ms,
                self.frame,
                self.time().game_ms,
                self.visit,
            ),
        )?;
        self.pending_point = None;
        self.control()
    }

    fn control(&mut self) -> io::Result<bool> {
        println!("POINT\t{}", self.points);
        io::stdout().flush()?;
        let mut command = String::new();
        if Read::take(&mut self.commands, 65).read_line(&mut command)? == 0 {
            return Err(io::Error::other("oracle controller disconnected at WAIT"));
        }
        if command.len() > 64 {
            return Err(io::Error::other(
                "oracle controller command exceeds 64 bytes",
            ));
        }
        match command.trim() {
            "stop" => Ok(false),
            command if command.starts_with("continue ") => {
                let visit = command[9..].parse::<u64>().map_err(io::Error::other)?;
                if visit <= self.visit {
                    if self.complete_checkpoint_round {
                        return Err(io::Error::other(
                            "next oracle visit must follow all WAIT visits drained in the completed round",
                        ));
                    }
                    return Err(io::Error::other("next oracle visit must increase"));
                }
                self.refresh_inputs()?;
                self.target_visit = visit;
                Ok(true)
            }
            _ => Err(io::Error::other("expected continue or stop at WAIT")),
        }
    }

    pub(super) fn finish(
        &mut self,
        result: &std::result::Result<yuris_core::vm::Stop, yuris_core::vm::Error>,
    ) -> io::Result<()> {
        self.flush_sound()?;
        self.sound.flush()?;
        let workers = self
            .draw_workers
            .map_or_else(String::new, |workers| format!("draw_workers={workers}\n"));
        fs::write(
            self.out.join("result.txt"),
            format!(
                "{result:?}\nframes={}\npoints={}\n{workers}",
                self.frame, self.points
            ),
        )?;
        if result.is_ok() && self.pending_point.is_some() {
            return Err(io::Error::other(
                "selected oracle WAIT did not reach a completed input round",
            ));
        }
        if result.is_ok() && (self.points == 0 || self.visit < self.target_visit) {
            return Err(io::Error::other(
                "oracle run ended before the requested checkpoint",
            ));
        }
        if result.is_ok() && !self.capture_rounds.is_empty() {
            return Err(io::Error::other(
                "oracle run ended before the requested completed rounds",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::{Assets as RoundAssets, Display as RoundDisplay, TextHost as RoundTextHost};
    use std::{cell::RefCell as RoundCell, collections::HashMap as RoundMap, rc::Rc as RoundRc};
    use yuris_core::vm::{Host as RoundHost, Program as RoundProgram, Stop as RoundStop};
    use yuris_core::ybn::{
        Command as RoundCommand, CommandArgument as RoundArgument, Commands as RoundCommands,
        Label as RoundLabel, Labels as RoundLabels, Script as RoundScript,
        Variable as RoundVariable, VariableInitial as RoundInitial, VariableScope as RoundScope,
        Variables as RoundVariables,
    };

    use std::sync::atomic::{AtomicUsize, Ordering};

    fn session() -> Session {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let out = std::env::temp_dir().join(format!(
            "yuris-oracle-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&out).unwrap();
        Session {
            seed: 0,
            caption: Vec::new(),
            ticks: (1..=905)
                .map(|frame| Tick {
                    ms: frame * 1000 / 60,
                    x: 4,
                    y: 5,
                    left: (902..904).contains(&frame),
                })
                .collect(),
            frame: 0,
            out: out.clone(),
            visit: 0,
            target_visit: 466,
            points: 0,
            sound: io::BufWriter::new(File::create_new(out.join("sound.tsv")).unwrap()),
            repeated_advance: None,
            sound_rows: 0,
            environment: std::collections::BTreeMap::new(),
            window_states: std::collections::BTreeMap::new(),
            window_activity: std::collections::BTreeMap::new(),
            display_size: (1920, 1080),
            manifest: Manifest {
                wait: manifest::WaitPoint {
                    script: 7,
                    index: 3,
                    offset: 16,
                },
                fields: vec![Field::Integer {
                    script: 11,
                    slot: 2,
                }],
            },
            config: None,
            #[cfg(windows)]
            save_engine: None,
            trace_input: false,
            capture_rounds: Default::default(),
            complete_checkpoint_round: false,
            pending_point: None,
            input_files: None,
            commands: Box::new(io::Cursor::new(b"stop\n".to_vec())),
            draw_workers: None,
        }
    }

    fn close(session: Session) {
        let out = session.out.clone();
        drop(session);
        assert!(out.starts_with(std::env::temp_dir()));
        fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn selected_rounds_capture_the_completed_canvas_without_consuming_input() {
        let mut session = session();
        session.capture_rounds.insert(1);
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        session.capture_round(Some(&graphics)).unwrap();
        assert!(
            !session.out.join("rounds").exists(),
            "bootstrap is not a completed round"
        );
        session.next_frame().unwrap();
        session.capture_round(Some(&graphics)).unwrap();
        assert!(session.out.join("rounds/round-000001/rgba.bin").exists());
        assert_eq!(
            fs::read_to_string(session.out.join("rounds/round-000001/phase.tsv")).unwrap(),
            "1\t16\tafter_all_task_passes_before_next_input\t4\t3\n"
        );
        assert_eq!(session.frame, 1);
        assert!(session.capture_rounds.is_empty());
        session.capture_round(None).unwrap();
        assert_eq!(session.next_frame().unwrap().unwrap().time.game_ms, 33);
        close(session);
    }

    #[test]
    fn round_requests_are_bounded_sorted_unique_and_within_the_input_timeline() {
        assert_eq!(
            parse_capture_rounds(b"1\n905\n", 905)
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            [1, 905]
        );
        for bytes in [
            b"".as_slice(),
            b"0\n",
            b"906\n",
            b"2\n1\n",
            b"1\n1\n",
            b"x\n",
            b"\xff",
        ] {
            assert!(parse_capture_rounds(bytes, 905).is_err(), "{bytes:?}");
        }
        let too_many: String = (1..=201).map(|round| format!("{round}\n")).collect();
        assert!(parse_capture_rounds(too_many.as_bytes(), 905).is_err());
    }

    #[test]
    fn a_pre_wait_stop_does_not_fabricate_the_requested_round_end() {
        let mut session = session();
        session.points = 1;
        session.visit = session.target_visit;
        session.capture_rounds.insert(1);
        let error = session
            .finish(&Ok(yuris_core::vm::Stop::Checkpoint))
            .unwrap_err();
        assert!(error.to_string().contains("completed rounds"));
        assert!(!session.out.join("rounds").exists());
        close(session);
    }

    #[test]
    fn oversized_round_canvases_are_rejected_before_drawing_or_creating_artifacts() {
        let mut session = session();
        session.frame = 1;
        session.capture_rounds.insert(1);
        let mut graphics = Graphics::new((4, 3), Default::default()).unwrap();
        graphics.size = (8192, 8192);
        assert!(session.capture_round(Some(&graphics)).is_err());
        assert!(!session.out.join("rounds").exists());
        assert!(session.capture_rounds.contains(&1));
        close(session);
    }

    struct Values;
    impl VariableView for Values {
        fn integer(&self, script: u32, slot: u16, indices: &[i64]) -> io::Result<i64> {
            match (script, slot, indices) {
                (11, 2, []) => Ok(-9),
                (12, 5, [i, j]) if (0..2).contains(i) && (0..3).contains(j) => Ok(i * 10 + j),
                _ => panic!("unexpected observed integer"),
            }
        }
        fn bytes(
            &self,
            script: u32,
            slot: u16,
            indices: &[i64],
            max_bytes: usize,
        ) -> io::Result<Vec<u8>> {
            assert_eq!((script, slot, indices, max_bytes), (13, 6, &[][..], 4));
            Ok(b"A\0B".to_vec())
        }
    }

    fn point(script: u32, index: u32, offset: u64) -> WaitCheckpoint {
        WaitCheckpoint {
            site: yuris_core::vm::Site {
                script,
                offset,
                line: 0,
                opcode: 0,
            },
            index,
            game_ms: 70,
        }
    }

    #[test]
    fn completed_pixels_keep_wait_state_and_do_not_consume_input() {
        let mut session = session();
        session.complete_checkpoint_round = true;
        session.target_visit = 1;
        session.next_frame().unwrap();
        let mut graphics = Graphics::new((4, 3), Default::default()).unwrap();
        graphics.version = 555;
        graphics.set_draw_workers(1);
        graphics
            .scene
            .get_mut("actor", 0, true)
            .unwrap()
            .unwrap()
            .bitmap = Some(yuris_host::Bitmap::solid(4, 3, [20, 40, 60, 255]).unwrap());
        graphics.present("previous drawing state").unwrap();
        let mut selected = point(7, 3, 16);
        selected.game_ms = 16;
        assert!(session.checkpoint(selected, &Values, &graphics).unwrap());
        let out = session.out.join("point-0001");
        assert!(!out.join("completed-rgba.bin").exists());
        assert!(session.next_frame().is_err());
        graphics
            .scene
            .get_mut("actor", 0, false)
            .unwrap()
            .unwrap()
            .bitmap = Some(yuris_host::Bitmap::solid(4, 3, [25, 45, 65, 255]).unwrap());
        graphics
            .present("same input round after the other tasks")
            .unwrap();
        assert!(!session.complete_round_point(Some(&graphics)).unwrap());
        assert_eq!((session.frame, session.visit, session.points), (1, 1, 1));
        assert_eq!(
            fs::read(out.join("rgba.bin")).unwrap(),
            [20, 40, 60, 255].repeat(12)
        );
        assert_eq!(
            fs::read(out.join("completed-rgba.bin")).unwrap(),
            [25, 45, 65, 255].repeat(12)
        );
        assert_eq!(
            fs::read_to_string(out.join("point.tsv")).unwrap(),
            "7\t3\t16\t1\t1\t16\n"
        );
        assert_eq!(
            fs::read_to_string(out.join("fields.tsv")).unwrap(),
            "2\t1\t-9\n"
        );
        assert_eq!(
            fs::read_to_string(out.join("pixel-phase.tsv")).unwrap(),
            "state\t1\t1\t16\tbefore_wait_operands\npixels\t1\t16\tafter_all_task_passes_before_next_input\t4\t3\ndrained_wait_visit\t1\n"
        );
        assert!(session.pending_point.is_none());
        close(session);
    }

    #[test]
    fn completed_point_does_not_read_control_at_the_wait() {
        let mut session = session();
        session.complete_checkpoint_round = true;
        session.target_visit = 1;
        session.commands = Box::new(io::Cursor::new(b"invalid\n".to_vec()));
        session.next_frame().unwrap();
        let mut graphics = Graphics::new((4, 3), Default::default()).unwrap();
        assert!(
            session
                .checkpoint(point(7, 3, 16), &Values, &graphics)
                .unwrap()
        );
        graphics.present("round one").unwrap();
        let error = session.complete_round_point(Some(&graphics)).unwrap_err();
        assert!(error.to_string().contains("expected continue or stop"));
        assert_eq!(session.frame, 1);
        close(session);
    }

    #[test]
    fn completed_round_continue_must_follow_already_drained_visits() {
        for (next, accepted) in [(2, false), (3, true)] {
            let mut session = session();
            session.complete_checkpoint_round = true;
            session.target_visit = 1;
            session.commands = Box::new(io::Cursor::new(format!("continue {next}\n").into_bytes()));
            session.next_frame().unwrap();
            let mut graphics = Graphics::new((4, 3), Default::default()).unwrap();
            assert!(
                session
                    .checkpoint(point(7, 3, 16), &Values, &graphics)
                    .unwrap()
            );
            // A second WAIT in this round is visited while the first stays frozen.
            assert!(
                session
                    .checkpoint(point(7, 3, 16), &Values, &graphics)
                    .unwrap()
            );
            assert_eq!((session.points, session.visit), (1, 2));
            graphics.present("round one").unwrap();
            let result = session.complete_round_point(Some(&graphics));
            if accepted {
                assert!(result.unwrap());
                assert_eq!(session.target_visit, 3);
            } else {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("all WAIT visits drained")
                );
                assert_eq!(session.target_visit, 1);
            }
            assert_eq!(session.frame, 1);
            assert!(
                fs::read_to_string(session.out.join("point-0001/point.tsv"))
                    .unwrap()
                    .contains("\t1\t1\t70\n")
            );
            close(session);
        }
    }

    #[test]
    fn pending_completion_rejects_another_round_and_oversized_canvas() {
        let mut session = session();
        session.complete_checkpoint_round = true;
        session.target_visit = 1;
        session.next_frame().unwrap();
        let mut graphics = Graphics::new((4, 3), Default::default()).unwrap();
        assert!(
            session
                .checkpoint(point(7, 3, 16), &Values, &graphics)
                .unwrap()
        );
        assert!(
            session
                .complete_round_point(None)
                .unwrap_err()
                .to_string()
                .contains("no canvas")
        );
        session.frame = 2;
        assert!(
            session
                .complete_round_point(Some(&graphics))
                .unwrap_err()
                .to_string()
                .contains("round changed")
        );
        session.frame = 1;
        graphics.size = (8192, 8192);
        assert!(
            session
                .complete_round_point(Some(&graphics))
                .unwrap_err()
                .to_string()
                .contains("64 MiB")
        );
        assert!(session.pending_point.is_some());
        assert!(!session.out.join("point-0001/pixel-phase.tsv").exists());
        close(session);
    }

    #[test]
    fn a_pending_wait_cannot_be_reported_as_a_completed_round() {
        let mut session = session();
        session.complete_checkpoint_round = true;
        session.target_visit = 1;
        assert!(session.complete_round_point(None).unwrap());
        session.next_frame().unwrap();
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        assert!(
            session
                .checkpoint(point(7, 3, 16), &Values, &graphics)
                .unwrap()
        );
        assert!(
            session
                .finish(&Ok(yuris_core::vm::Stop::Checkpoint))
                .unwrap_err()
                .to_string()
                .contains("did not reach a completed input round")
        );
        assert!(!session.out.join("point-0001/completed-rgba.bin").exists());
        close(session);
    }

    #[test]
    fn checkpoints_count_only_the_manifest_wait_and_export_the_requested_visit() {
        let mut session = session();
        session.target_visit = 2;
        session.manifest.fields = vec![
            Field::Bytes {
                script: 13,
                slot: 6,
                max_bytes: 4,
            },
            Field::Integer {
                script: 11,
                slot: 2,
            },
            Field::Matrix {
                script: 12,
                slot: 5,
                rows: 2,
                columns: 3,
            },
        ];
        session.commands = Box::new(io::Cursor::new(b"continue 4\nstop\n".to_vec()));
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        for wrong in [point(8, 3, 16), point(7, 4, 16), point(7, 3, 17)] {
            assert!(session.checkpoint(wrong, &Values, &graphics).unwrap());
            assert_eq!(session.visit, 0);
        }
        assert!(
            session
                .checkpoint(point(7, 3, 16), &Values, &graphics)
                .unwrap()
        );
        assert_eq!((session.visit, session.points), (1, 0));
        assert!(
            session
                .checkpoint(point(7, 3, 16), &Values, &graphics)
                .unwrap()
        );
        assert_eq!(
            (session.visit, session.points, session.target_visit),
            (2, 1, 4)
        );
        assert!(session.finish(&Ok(yuris_core::vm::Stop::End)).is_err());
        let out = session.out.join("point-0001");
        assert_eq!(
            fs::read_to_string(out.join("point.tsv")).unwrap(),
            "7\t3\t16\t2\t0\t70\n"
        );
        assert_eq!(
            fs::read_to_string(out.join("fields.tsv")).unwrap(),
            "6\t3\t1\n2\t1\t-9\n"
        );
        assert_eq!(fs::read(out.join("slot-6-raw.bin")).unwrap(), b"A\0B");
        assert_eq!(fs::read(out.join("slot-6.bin")).unwrap(), b"A");
        let bytes = fs::read(out.join("slot-5-i64le.bin")).unwrap();
        let values: Vec<_> = bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|v| i64::from_le_bytes(*v))
            .collect();
        assert_eq!(values, [0, 1, 2, 10, 11, 12]);
        assert!(
            session
                .checkpoint(point(7, 3, 16), &Values, &graphics)
                .unwrap()
        );
        assert!(
            !session
                .checkpoint(point(7, 3, 16), &Values, &graphics)
                .unwrap()
        );
        assert_eq!((session.visit, session.points), (4, 2));
        assert_eq!(
            fs::read_to_string(session.out.join("wait-visits.tsv")).unwrap(),
            "1\t0\t70\n2\t0\t70\n3\t0\t70\n4\t0\t70\n"
        );
        assert!(
            session
                .finish(&Ok(yuris_core::vm::Stop::Checkpoint))
                .is_ok()
        );
        close(session);
    }

    #[test]
    fn checkpoint_control_rejects_nonincreasing_invalid_and_missing_commands() {
        for command in ["continue 1\n", "continue x\n", "other\n", ""] {
            let mut session = session();
            session.target_visit = 1;
            session.commands = Box::new(io::Cursor::new(command.as_bytes().to_vec()));
            let graphics = Graphics::new((4, 3), Default::default()).unwrap();
            assert!(
                session
                    .checkpoint(point(7, 3, 16), &Values, &graphics)
                    .is_err()
            );
            close(session);
        }
        let mut session = session();
        session.target_visit = 1;
        session.commands = Box::new(io::Cursor::new(
            format!("stop{}\n", " ".repeat(4096)).into_bytes(),
        ));
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        assert!(
            session
                .checkpoint(point(7, 3, 16), &Values, &graphics)
                .is_err()
        );
        close(session);
    }

    #[test]
    fn checkpoint_visit_overflow_is_an_error() {
        let mut session = session();
        session.visit = u64::MAX;
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        assert!(
            session
                .checkpoint(point(7, 3, 16), &Values, &graphics)
                .is_err()
        );
        close(session);
    }

    #[test]
    fn measured_window_queries_require_the_current_tick() {
        use yuris_core::vm::VisualOperand;
        let mut session = session();
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        let query = |name| VisualCommand {
            name: b"WINDOWINFO",
            operands: vec![VisualOperand::new(name, VisualResult::Unchanged)],
        };
        assert!(session.query(&query(b"X"), &graphics).is_err());
        session.window_states.insert(1, [0, 0, 0, -1, -1, -1]);
        session
            .environment
            .insert(1, [-30, 40, 120, 90, 2, 0, 1920, 1080]);
        session.frame = 1;
        for (name, expected) in [
            (b"X".as_slice(), -30),
            (b"Y", 40),
            (b"WSX", 120),
            (b"WSY", 90),
            (b"DISPLAYNO", 2),
            (b"SX", 4),
            (b"SY", 3),
        ] {
            assert!(
                matches!(session.query(&query(name),&graphics).unwrap(),Some(VisualResult::Integer(value)) if value==expected)
            );
        }
        session.frame = 2;
        assert!(session.query(&query(b"X"), &graphics).is_err());
        close(session);
    }

    #[test]
    fn oracle_accepts_an_explicit_window_activity_recording() {
        let args: Vec<OsString> = [
            "--script",
            "input.tsv",
            "--out",
            "output",
            "--environment",
            "environment.tsv",
            "--manifest",
            "manifest.tsv",
            "--seed",
            "0",
            "--visit",
            "2",
            "--window-activity",
            "activity.tsv",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        assert_eq!(
            options(&args).unwrap().window_activity,
            Some(PathBuf::from("activity.tsv"))
        );
        let mut duplicate = args;
        duplicate.extend(["--window-activity", "other.tsv"].map(OsString::from));
        assert!(
            options(&duplicate)
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );
    }

    #[test]
    fn recorded_activity_reaches_the_query_and_refresh_keeps_previous_observations() {
        use yuris_core::vm::VisualOperand;
        let mut session = session();
        session.ticks.truncate(3);
        let activity = session.out.join("activity.tsv");
        let files = InputFiles {
            ticks: session.out.join("ticks.tsv"),
            environment: session.out.join("environment.tsv"),
            window_states: Some(session.out.join("states.tsv")),
            window_activity: Some(activity.clone()),
        };
        fs::write(
            &files.ticks,
            "1\t16\t4\t5\t0\n2\t33\t4\t5\t0\n3\t50\t4\t5\t0\n",
        )
        .unwrap();
        fs::write(&files.environment, "1\t0\t0\t4\t3\t0\t0\t1920\t1080\n").unwrap();
        fs::write(
            files.window_states.as_ref().unwrap(),
            "1\t0\t0\t0\t-1\t-1\t-1\n2\t0\t0\t0\t-1\t-1\t-1\n3\t0\t0\t0\t-1\t-1\t-1\n",
        )
        .unwrap();
        fs::write(&activity, "1\t0\n2\t2\n").unwrap();
        session.input_files = Some(files);
        session.refresh_inputs().unwrap();
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        let query = VisualCommand {
            name: b"WINDOWINFO",
            operands: vec![VisualOperand::new(b"ACTIVE", VisualResult::Integer(0))],
        };
        for (frame, expected) in [(1, 0), (2, 2)] {
            session.frame = frame;
            assert!(matches!(session.query(&query, &graphics).unwrap(),
                Some(VisualResult::Integer(value)) if value == expected));
        }
        for lower in [b"CAPTION".as_slice(), b"SX"] {
            let combined = VisualCommand {
                name: b"WINDOWINFO",
                operands: vec![
                    VisualOperand::new(b"ACTIVE", VisualResult::Integer(0)),
                    VisualOperand::new(lower, VisualResult::Unchanged),
                ],
            };
            assert!(matches!(
                session.query(&combined, &graphics).unwrap(),
                Some(VisualResult::Integer(2))
            ));
        }
        let higher = VisualCommand {
            name: b"WINDOWINFO",
            operands: vec![
                VisualOperand::new(b"ACTIVE", VisualResult::Integer(0)),
                VisualOperand::new(b"EXIST", VisualResult::Unchanged),
            ],
        };
        assert!(session.query(&higher, &graphics).is_err());
        session.frame = 3;
        assert!(session.query(&query, &graphics).is_err());
        fs::write(&activity, "1\t0\n2\t1\n").unwrap();
        assert!(session.refresh_inputs().is_err());
        assert_eq!(session.window_activity.get(&2), Some(&2));
        fs::write(&activity, "1\t0\n2\t2\n3\t1\n").unwrap();
        session.refresh_inputs().unwrap();
        assert!(matches!(
            session.query(&query, &graphics).unwrap(),
            Some(VisualResult::Integer(1))
        ));
        close(session);
    }

    #[test]
    fn absent_activity_input_keeps_legacy_combined_queries() {
        use yuris_core::vm::VisualOperand;
        let mut session = session();
        session.frame = 1;
        session.window_states.insert(1, [0, 0, 0, -1, -1, -1]);
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        let query = |other| VisualCommand {
            name: b"WINDOWINFO",
            operands: vec![
                VisualOperand::new(b"ACTIVE", VisualResult::Unchanged),
                VisualOperand::new(other, VisualResult::Unchanged),
            ],
        };
        assert!(matches!(
            session.query(&query(b"SX"), &graphics).unwrap(),
            Some(VisualResult::Integer(4))
        ));
        session.caption = b"caption".to_vec();
        assert!(
            matches!(session.query(&query(b"CAPTION"), &graphics).unwrap(), Some(VisualResult::Text(value)) if value == b"caption")
        );
        close(session);
    }

    #[test]
    fn oracle_options_require_reproducible_inputs_and_reject_duplicates() {
        let base = [
            "--script",
            "input.tsv",
            "--out",
            "output",
            "--environment",
            "environment.tsv",
            "--manifest",
            "manifest.tsv",
            "--seed",
            "0",
            "--visit",
            "2",
        ];
        let args: Vec<OsString> = base.iter().map(OsString::from).collect();
        let parsed = options(&args).unwrap();
        assert!(!parsed.complete_checkpoint_round);
        assert_eq!(
            (parsed.seed, parsed.visit, parsed.trace_input),
            (0, 2, false)
        );
        assert_eq!(parsed.manifest, PathBuf::from("manifest.tsv"));
        #[cfg(windows)]
        {
            let mut selected = args.clone();
            selected.extend(["--save-engine", "engine.exe"].map(OsString::from));
            let parsed = options(&selected);
            assert!(parsed.is_ok());
            let parsed = parsed.unwrap();
            assert_eq!(parsed.save_engine, Some(PathBuf::from("engine.exe")));
            selected.extend(["--save-engine", "other.exe"].map(OsString::from));
            assert!(options(&selected).is_err());
        }
        #[cfg(not(windows))]
        {
            let mut selected = args.clone();
            selected.extend(["--save-engine", "engine.exe"].map(OsString::from));
            assert!(
                options(&selected)
                    .unwrap_err()
                    .to_string()
                    .contains("requires Windows")
            );
        }
        for i in (0..base.len()).step_by(2) {
            let mut missing = args.clone();
            missing.drain(i..i + 2);
            assert!(options(&missing).is_err());
        }
        for tail in [
            vec!["--seed", "1"],
            vec!["--unknown", "value"],
            vec!["--config"],
            vec!["--save-engine"],
            vec!["--trace-input", "--trace-input"],
            vec!["--complete-checkpoint-round", "--complete-checkpoint-round"],
        ] {
            let mut invalid = args.clone();
            invalid.extend(tail.into_iter().map(OsString::from));
            assert!(options(&invalid).is_err());
        }
        for invalid in ["0", "-1", "abc", "18446744073709551616"] {
            let mut invalid_args = args.clone();
            *invalid_args.last_mut().unwrap() = invalid.into();
            assert!(options(&invalid_args).is_err());
        }
        let mut explicit = args;
        explicit.extend([
            OsString::from("--complete-checkpoint-round"),
            OsString::from("--trace-input"),
            OsString::from("--config"),
            OsString::from("before.sd"),
        ]);
        let explicit = options(&explicit).unwrap();
        assert!(explicit.trace_input);
        assert!(explicit.complete_checkpoint_round);
        assert_eq!(explicit.config, Some(PathBuf::from("before.sd")));
    }

    #[cfg(windows)]
    #[test]
    fn selected_engine_reaches_shared_save_initialization() {
        let mut state = session();
        state.save_engine = Some(PathBuf::from("missing-engine.exe"));
        let game = state.out.join("game");
        let physical = state.out.join("physical-store");
        fs::create_dir(&game).unwrap();
        let mut config = [0; 128];
        config[84..88].copy_from_slice(&1u32.to_le_bytes());
        fs::write(game.join("yssfs.dat"), config).unwrap();
        let output = Output::Oracle(Box::new(state));
        let result = super::super::select_save_engine(&game, None, &output);
        assert!(result.is_err());
        let error = result.err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(error.to_string().contains("requires YURIS_SAVE_DIR"));
        let store =
            super::super::save::Files::for_run(&game, Some(555), false, Some(physical.clone()))
                .unwrap();
        assert_eq!(store.as_ref().unwrap().system_paths().unwrap().save_mode, 1);
        assert_eq!(
            store.as_ref().unwrap().system_paths().unwrap().save_path,
            None
        );
        let result = super::super::select_save_engine(&game, store, &output);
        assert!(result.is_err());
        let error = result.err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(!physical.exists());
        let Output::Oracle(mut state) = output else {
            unreachable!()
        };
        state.save_engine = None;
        let output = Output::Oracle(state);
        let result = super::super::select_save_engine(&game, None, &output);
        assert!(result.is_ok());
        assert!(result.unwrap().is_none());
        let Output::Oracle(state) = output else {
            unreachable!()
        };
        close(*state);
    }

    #[test]
    fn explicit_input_tracing_records_every_consumed_tick() {
        let mut session = session();
        session.trace_input = true;
        for _ in 0..2 {
            session.next_frame().unwrap().unwrap();
        }
        assert_eq!(
            fs::read_to_string(session.out.join("input-consumption.tsv")).unwrap(),
            "1\t16\t4\t5\t0\n2\t33\t4\t5\t0\n"
        );
        close(session);
    }

    #[test]
    fn continuing_loads_future_input_and_appended_observations_atomically() {
        let mut session = session();
        let files = InputFiles {
            ticks: session.out.join("ticks.tsv"),
            environment: session.out.join("environment.tsv"),
            window_states: Some(session.out.join("states.tsv")),
            window_activity: None,
        };
        fs::write(
            &files.ticks,
            "1\t16\t4\t5\t0\n2\t33\t4\t5\t0\n3\t50\t4\t5\t0\n",
        )
        .unwrap();
        fs::write(&files.environment, "1\t0\t0\t4\t3\t0\t0\t1920\t1080\n").unwrap();
        fs::write(
            files.window_states.as_ref().unwrap(),
            "1\t0\t0\t0\t-1\t-1\t-1\n",
        )
        .unwrap();
        let initial = inputs::load(&files).unwrap();
        session.ticks = initial.ticks;
        session.environment = initial.environment;
        session.window_states = initial.window_states;
        session.input_files = Some(files.clone());
        session.frame = 1;
        session.target_visit = 1;
        session.commands = Box::new(io::Cursor::new(b"continue 3\n".to_vec()));
        fs::write(
            &files.ticks,
            "1\t16\t4\t5\t0\n2\t33\t4\t5\t1\n3\t50\t4\t5\t0\n",
        )
        .unwrap();
        fs::write(
            &files.environment,
            "1\t0\t0\t4\t3\t0\t0\t1920\t1080\n2\t7\t8\t4\t3\t0\t0\t1920\t1080\n",
        )
        .unwrap();
        fs::write(
            files.window_states.as_ref().unwrap(),
            "1\t0\t0\t0\t-1\t-1\t-1\n2\t1\t0\t0\t-1\t-1\t-1\n",
        )
        .unwrap();
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        assert!(
            session
                .checkpoint(point(7, 3, 16), &Values, &graphics)
                .unwrap()
        );
        assert_eq!(session.target_visit, 3);
        assert!(session.next_frame().unwrap().unwrap().keys[1]);
        assert_eq!(session.environment[&2][0], 7);
        assert_eq!(session.window_states[&2][0], 1);
        let previous = (
            session.ticks.clone(),
            session.environment.clone(),
            session.window_states.clone(),
        );
        fs::write(
            &files.ticks,
            "1\t16\t4\t5\t1\n2\t33\t4\t5\t1\n3\t50\t4\t5\t0\n",
        )
        .unwrap();
        assert!(session.refresh_inputs().is_err());
        assert_eq!(
            (
                session.ticks.clone(),
                session.environment.clone(),
                session.window_states.clone()
            ),
            previous
        );
        close(session);
    }

    #[test]
    fn fixed_ticks_consume_the_press_and_release_in_the_requested_round() {
        let mut session = session();
        for frame in 1..=905 {
            let input = session.next_frame().unwrap().unwrap();
            let expected = frame * 1000 / 60;
            assert_eq!(
                (
                    input.time.elapsed_ms,
                    input.time.game_ms,
                    input.time.system_ms
                ),
                (expected, expected, expected)
            );
            assert_eq!(input.keys[1], (902..904).contains(&frame));
            assert_eq!(input.mouse_pressed, (frame == 902).then_some(1));
            assert_eq!(input.cursors[0], (4, 5, true));
            assert_eq!(session.time().game_ms, expected);
        }
        assert!(session.next_frame().unwrap().is_none());
        close(session);
    }

    #[test]
    fn input_consumption_is_not_traced_without_an_explicit_request() {
        let mut session = session();
        while session.next_frame().unwrap().is_some() {}
        assert!(!session.out.join("input-consumption.tsv").exists());
        close(session);
    }

    #[test]
    fn a_successful_run_without_a_checkpoint_is_an_error() {
        let mut session = session();
        assert!(session.finish(&Ok(yuris_core::vm::Stop::End)).is_err());
        assert!(
            fs::read_to_string(session.out.join("result.txt"))
                .unwrap()
                .contains("points=0")
        );
        close(session);
    }

    #[test]
    fn unmeasured_window_states_are_errors() {
        use yuris_core::vm::VisualOperand;
        let session = session();
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        for number in 1..4 {
            let command = VisualCommand {
                name: b"WINDOWINFO",
                operands: vec![
                    VisualOperand::new(b"NO", VisualResult::Integer(number)),
                    VisualOperand::new(b"X", VisualResult::Unchanged),
                ],
            };
            assert!(session.query(&command, &graphics).is_err());
        }
        for name in [b"FULLSCREEN".as_slice(), b"FULLSCREEN2"] {
            let command = VisualCommand {
                name: b"WINDOWINFO",
                operands: vec![VisualOperand::new(name, VisualResult::Unchanged)],
            };
            assert!(session.query(&command, &graphics).is_err());
        }
        close(session);
    }

    #[test]
    fn a_measured_missing_main_window_precedes_its_configured_fields() {
        use yuris_core::vm::VisualOperand;
        let mut session = session();
        session.caption = b"configured caption".to_vec();
        session.window_states.insert(0, [1, 7, -1, -1, -1, -1]);
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        let query = |name| VisualCommand {
            name: b"WINDOWINFO",
            operands: vec![VisualOperand::new(name, VisualResult::Unchanged)],
        };
        for name in [b"FULLSCREEN".as_slice(), b"FULLSCREEN2", b"SX", b"SY"] {
            assert!(matches!(
                session.query(&query(name), &graphics).unwrap(),
                Some(VisualResult::Integer(0))
            ));
        }
        assert!(
            matches!(session.query(&query(b"CAPTION"),&graphics).unwrap(),Some(VisualResult::Text(text)) if text.is_empty())
        );
        assert!(matches!(
            session.query(&query(b"ACTIVE"), &graphics).unwrap(),
            Some(VisualResult::Integer(0))
        ));
        session.input_files = Some(InputFiles {
            ticks: session.out.join("unused-ticks.tsv"),
            environment: session.out.join("unused-environment.tsv"),
            window_states: None,
            window_activity: Some(session.out.join("empty-activity.tsv")),
        });
        assert!(matches!(
            session.query(&query(b"ACTIVE"), &graphics).unwrap(),
            Some(VisualResult::Integer(0))
        ));
        close(session);
    }

    #[test]
    fn secondary_windows_use_only_measured_absence() {
        use yuris_core::vm::VisualOperand;
        let mut session = session();
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        session.window_states.insert(0, [0, 0, 0, -1, -1, 2]);
        let query = |number, name| VisualCommand {
            name: b"WINDOWINFO",
            operands: vec![
                VisualOperand::new(b"NO", VisualResult::Integer(number)),
                VisualOperand::new(name, VisualResult::Unchanged),
            ],
        };
        for number in [1, 2] {
            assert!(matches!(
                session.query(&query(number, b"EXIST"), &graphics).unwrap(),
                Some(VisualResult::Integer(0))
            ));
            assert!(
                matches!(session.query(&query(number,b"CAPTION"),&graphics).unwrap(),Some(VisualResult::Text(text)) if text.is_empty())
            );
            assert!(
                session
                    .query(&query(number, b"UNKNOWN"), &graphics)
                    .is_err()
            );
        }
        assert!(session.query(&query(3, b"EXIST"), &graphics).is_err());
        session.frame = 1;
        assert!(session.query(&query(2, b"EXIST"), &graphics).is_err());
        close(session);
    }

    #[test]
    fn fullscreen_queries_replay_measured_bytes_including_the_startup_tick() {
        use yuris_core::vm::VisualOperand;
        let mut session = session();
        let graphics = Graphics::new((4, 3), Default::default()).unwrap();
        session.window_states.insert(0, [-1, 7, 0, -1, -1, -1]);
        session.window_states.insert(2, [1, -128, 0, -1, -1, -1]);
        let both = VisualCommand {
            name: b"WINDOWINFO",
            operands: vec![
                VisualOperand::new(b"FULLSCREEN", VisualResult::Unchanged),
                VisualOperand::new(b"FULLSCREEN2", VisualResult::Unchanged),
            ],
        };
        assert!(matches!(
            session.query(&both, &graphics).unwrap(),
            Some(VisualResult::Integer(-1))
        ));
        for (frame, expected) in [(0, [-1, 7]), (2, [1, -128])] {
            session.frame = frame;
            for (name, value) in [
                (b"FULLSCREEN".as_slice(), expected[0]),
                (b"FULLSCREEN2", expected[1]),
            ] {
                let query = VisualCommand {
                    name: b"WINDOWINFO",
                    operands: vec![VisualOperand::new(name, VisualResult::Unchanged)],
                };
                assert!(
                    matches!(session.query(&query,&graphics).unwrap(),Some(VisualResult::Integer(actual)) if actual==value)
                );
                session.frame = frame + 1;
                assert!(session.query(&query, &graphics).is_err());
                session.frame = frame;
            }
        }
        close(session);
    }

    #[test]
    fn repeated_sound_polls_keep_their_count_and_order() {
        let mut session = session();
        session
            .sound(SoundOutput::Advance { audio_ms: 16 })
            .unwrap();
        session
            .sound(SoundOutput::Advance { audio_ms: 16 })
            .unwrap();
        session
            .sound(SoundOutput::Interval {
                audio_ms: 17,
                game_ms: 17,
            })
            .unwrap();
        session
            .sound(SoundOutput::Advance { audio_ms: 16 })
            .unwrap();
        session.flush_sound().unwrap();
        session.sound.flush().unwrap();
        let text = fs::read_to_string(session.out.join("sound.tsv")).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].ends_with("count=2"));
        assert!(lines[1].contains("Interval"));
        assert!(lines[2].ends_with("count=1"));
        close(session);
    }
    struct RoundControl {
        commands: io::Cursor<Vec<u8>>,
        out: PathBuf,
        reads: RoundRc<RoundCell<Vec<usize>>>,
    }

    impl io::Read for RoundControl {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            self.commands.read(bytes)
        }
    }

    impl BufRead for RoundControl {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            let consumed = fs::read_to_string(self.out.join("input-consumption.tsv"))?
                .lines()
                .count();
            assert!(
                self.out
                    .join(format!("point-{consumed:04}/pixel-phase.tsv"))
                    .exists()
            );
            self.reads.borrow_mut().push(consumed);
            self.commands.fill_buf()
        }
        fn consume(&mut self, amount: usize) {
            self.commands.consume(amount);
        }
    }

    struct RoundProbe {
        host: RoundTextHost<Vec<u8>, Vec<u8>>,
        paints: usize,
        reads: RoundRc<RoundCell<Vec<usize>>>,
    }

    impl RoundHost for RoundProbe {
        fn word(&mut self, _: yuris_core::vm::Site, _: &[u8]) -> io::Result<()> {
            Ok(())
        }
        fn draws(&self) -> bool {
            self.host.draws()
        }
        fn real_time(&self) -> bool {
            self.host.real_time()
        }
        fn script_version(&mut self, version: u32) {
            self.host.script_version(version);
        }
        fn poll_time(&mut self) -> io::Result<Option<Time>> {
            self.host.poll_time()
        }
        fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
            self.host.next_frame()
        }
        fn before_wait(
            &mut self,
            point: WaitCheckpoint,
            values: &dyn VariableView,
        ) -> io::Result<bool> {
            self.host.before_wait(point, values)
        }
        fn instruction(
            &mut self,
            _: yuris_core::vm::Site,
            command: &RoundCommand<'_>,
        ) -> io::Result<()> {
            if command.name == b"DEBUGLIST" {
                self.paints += 1;
                self.host
                    .graphics_mut()?
                    .scene
                    .get_mut("actor", 0, true)?
                    .unwrap()
                    .bitmap = Some(yuris_host::Bitmap::solid(
                    4,
                    3,
                    [(self.paints * 10) as u8, 40, 60, 255],
                )?);
            }
            Ok(())
        }
    }

    fn round_probe(commands: &[u8]) -> RoundProbe {
        let mut state = session();
        state.complete_checkpoint_round = true;
        state.target_visit = 1;
        state.trace_input = true;
        state.manifest.fields = vec![Field::Integer {
            script: 1,
            slot: 3000,
        }];
        let reads = RoundRc::new(RoundCell::new(Vec::new()));
        state.commands = Box::new(RoundControl {
            commands: io::Cursor::new(commands.to_vec()),
            out: state.out.clone(),
            reads: reads.clone(),
        });
        let host = RoundTextHost {
            scan: None,
            stdout: Vec::new(),
            stderr: Vec::new(),
            trace: false,
            choices: None,
            choices_shown: 0,
            product_code: None,
            saves: None,
            assets: RoundAssets::new(&state.out).unwrap(),
            fonts: crate::run::text_font::FontState::new(Default::default()),
            layers: crate::run::layer::Layers::default(),
            sound: crate::run::sound::SoundHost::new(None),
            ymv: Default::default(),
            movie: crate::run::movie::MovieHost::default(),
            dimensions: (4, 3),
            processors: 1,
            display: Some(RoundDisplay::Capture(Box::new(
                crate::run::render::Capture::oracle((4, 3)).unwrap(),
            ))),
            steps: 0,
            words: 0,
            commands: [false; 256],
            stubs: Default::default(),
            oracle: Some(Box::new(state)),
        };
        RoundProbe {
            host,
            paints: 0,
            reads,
        }
    }

    fn run_round_probe(
        probe: &mut RoundProbe,
    ) -> std::result::Result<RoundStop, yuris_core::vm::Error> {
        let definition = |name, names: &[&'static [u8]]| RoundCommand {
            name,
            arguments: names
                .iter()
                .map(|&name| RoundArgument {
                    name,
                    type_code: 0,
                    flags: 0,
                })
                .collect(),
        };
        let trailing = [0; 37 + 256];
        let commands = RoundCommands {
            reserved: 0,
            trailing: &trailing,
            commands: vec![
                definition(b"TASK", &[b"ID", b"#", b"Z"]),
                definition(b"DEBUGLIST", &[]),
                definition(b"WAIT", &[b"FRAME"]),
                definition(b"GO", &[b"#"]),
            ],
        };
        let integer = |value: i64| [b"L\x08\0".as_slice(), &value.to_le_bytes()].concat();
        let string = |value: &[u8]| {
            [
                vec![b'M'],
                ((value.len() + 2) as u16).to_le_bytes().to_vec(),
                vec![b'"'],
                value.to_vec(),
                vec![b'"'],
            ]
            .concat()
        };
        // SYSTEM and the lower-priority task visit the same WAIT in one input round.
        let steps = vec![
            (
                0u8,
                vec![
                    (0u16, string(b"low")),
                    (1, string(b"COMMON")),
                    (2, integer(0)),
                ],
            ),
            (1, vec![]),
            (2, vec![(0, integer(1))]),
            (3, vec![(0, string(b"COMMON"))]),
        ];
        let (mut code, mut arguments, mut data) = (Vec::new(), Vec::new(), Vec::new());
        for (opcode, fields) in steps {
            code.extend([opcode, fields.len() as u8, 0, 0]);
            for (id, bytes) in fields {
                arguments.extend(id.to_le_bytes());
                arguments.extend([if bytes[0] == b'M' { 3 } else { 1 }, 0]);
                arguments.extend((bytes.len() as u32).to_le_bytes());
                arguments.extend((data.len() as u32).to_le_bytes());
                data.extend(bytes);
            }
        }
        let mut bytes = b"YSTB".to_vec();
        bytes.extend(555u32.to_le_bytes());
        for word in [
            4,
            code.len() as u32,
            arguments.len() as u32,
            data.len() as u32,
            16,
            0,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(code);
        bytes.extend(arguments);
        bytes.extend(data);
        bytes.resize(bytes.len() + 16, 0);
        let scripts = RoundMap::from([(1, RoundScript::read(bytes, &commands, Some(0)).unwrap())]);
        probe.host.oracle.as_mut().unwrap().manifest.wait = manifest::WaitPoint {
            script: 1,
            index: 2,
            offset: scripts[&1].instructions().get(2).unwrap().offset,
        };
        let labels = RoundLabels {
            buckets: [0; 256],
            labels: [(b"SYSTEM_START".as_slice(), 0), (b"COMMON", 1)]
                .into_iter()
                .map(|(name, instruction)| RoundLabel {
                    name,
                    instruction,
                    checksum: 0,
                    script_id: 1,
                    if_depth: 0,
                    loop_depth: 0,
                })
                .collect(),
        };
        let variables = RoundVariables {
            variables: vec![RoundVariable {
                scope: RoundScope::Global,
                extension: 0,
                script_id: 0,
                slot: 3000,
                dimensions: vec![],
                initial: RoundInitial::Integer(123),
            }],
        };
        RoundProgram {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        }
        .run(probe, Limits::default())
    }

    fn close_round_probe(mut probe: RoundProbe) {
        let state = *probe.host.oracle.take().unwrap();
        drop(probe);
        close(state);
    }

    #[test]
    fn regression_completed_point_drains_same_round_waits_before_control() {
        let mut probe = round_probe(b"stop\n");
        assert_eq!(run_round_probe(&mut probe).unwrap(), RoundStop::Closed);
        let state = probe.host.oracle.as_ref().unwrap();
        assert_eq!(
            (state.frame, state.visit, state.points, probe.paints),
            (1, 2, 1, 2)
        );
        let out = state.out.join("point-0001");
        assert_eq!(
            fs::read(out.join("rgba.bin")).unwrap(),
            [10, 40, 60, 255].repeat(12)
        );
        assert_eq!(
            fs::read(out.join("completed-rgba.bin")).unwrap(),
            [20, 40, 60, 255].repeat(12)
        );
        assert_eq!(
            fs::read_to_string(out.join("fields.tsv")).unwrap(),
            "3000\t1\t123\n"
        );
        assert!(
            fs::read_to_string(out.join("pixel-phase.tsv"))
                .unwrap()
                .ends_with("drained_wait_visit\t2\n")
        );
        assert_eq!(*probe.reads.borrow(), vec![1]);
        close_round_probe(probe);
    }

    #[test]
    fn regression_completed_point_rejects_a_drained_visit_without_consuming_input() {
        let mut probe = round_probe(b"continue 2\n");
        let error = run_round_probe(&mut probe).unwrap_err();
        assert!(format!("{error:?}").contains("all WAIT visits drained"));
        let state = probe.host.oracle.as_ref().unwrap();
        assert_eq!((state.frame, state.visit, state.points), (1, 2, 1));
        assert_eq!(*probe.reads.borrow(), vec![1]);
        close_round_probe(probe);
    }

    #[test]
    fn regression_completed_point_continues_after_the_drained_visit() {
        let mut probe = round_probe(b"continue 3\nstop\n");
        assert_eq!(run_round_probe(&mut probe).unwrap(), RoundStop::Closed);
        let state = probe.host.oracle.as_ref().unwrap();
        assert_eq!((state.frame, state.visit, state.points), (2, 4, 2));
        assert_eq!(*probe.reads.borrow(), vec![1, 2]);
        let phase = fs::read_to_string(state.out.join("point-0002/pixel-phase.tsv")).unwrap();
        assert!(phase.starts_with("state\t3\t2\t33\tbefore_wait_operands\n"));
        assert!(phase.ends_with("drained_wait_visit\t4\n"));
        close_round_probe(probe);
    }
}
