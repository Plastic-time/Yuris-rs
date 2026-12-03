//! Offline input rounds and stopped WAIT observations. No window or audio device.
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use super::{Output, execute, render::graphics::Graphics};
use crate::Result;
use yuris_core::vm::{
    INPUT_KEYS, InputFrame, Limits, SoundOutput, Time, VariableView, WaitCheckpoint,
};
use yuris_core::vm::{VisualCommand, VisualResult};

struct Tick {
    ms: i64,
    x: i64,
    y: i64,
    left: bool,
}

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
    display_size: (i64, i64),
    commands: BufReader<io::Stdin>,
}

pub(crate) fn run(game: &Path, options: &[OsString]) -> Result<()> {
    let (mut input, mut out, mut seed, mut visit, mut environment) = (None, None, None, None, None);
    let mut options = options.iter();
    while let Some(option) = options.next() {
        let value = options.next().ok_or("oracle option requires a value")?;
        match option.to_str() {
            Some("--script") => input = Some(PathBuf::from(value)),
            Some("--out") => out = Some(PathBuf::from(value)),
            Some("--environment") => environment = Some(PathBuf::from(value)),
            Some("--seed") => seed = Some(value.to_str().ok_or("invalid seed")?.parse()?),
            Some("--visit") => visit = Some(value.to_str().ok_or("invalid visit")?.parse::<u64>()?),
            _ => return Err(format!("unknown oracle option {option:?}").into()),
        }
    }
    let input = input.ok_or("oracle requires --script")?;
    if input.metadata()?.len() > 2 * 1024 * 1024 {
        return Err("oracle input exceeds 2 MiB".into());
    }
    let mut ticks: Vec<Tick> = Vec::new();
    for line in BufReader::new(File::open(input)?).lines() {
        let line = line?;
        let values: Vec<i64> = line
            .split('\t')
            .map(str::parse)
            .collect::<std::result::Result<_, _>>()?;
        let [frame, ms, x, y, left] = values.as_slice() else {
            return Err("expected frame, milliseconds, X, Y, left".into());
        };
        if *frame != ticks.len() as i64 + 1
            || *ms < 0
            || ticks.last().is_some_and(|previous| previous.ms > *ms)
            || !matches!(left, 0 | 1)
            || ticks.len() >= 100_000
        {
            return Err("invalid or non-monotonic oracle input".into());
        }
        ticks.push(Tick {
            ms: *ms,
            x: *x,
            y: *y,
            left: *left == 1,
        });
    }
    if ticks.is_empty() {
        return Err("empty oracle input".into());
    }
    let out = out.ok_or("oracle requires --out")?;
    let environment = environment.ok_or("oracle requires --environment")?;
    if environment.metadata()?.len() > 16 * 1024 * 1024 {
        return Err("oracle environment exceeds 16 MiB".into());
    }
    let mut windows = std::collections::BTreeMap::new();
    for line in BufReader::new(File::open(environment)?).lines() {
        let values: Vec<i64> = line?
            .split('\t')
            .map(str::parse)
            .collect::<std::result::Result<_, _>>()?;
        let [frame, rest @ ..] = values.as_slice() else {
            return Err("empty oracle environment row".into());
        };
        let row: [i64; 8] = rest
            .try_into()
            .map_err(|_| "oracle environment needs eight fields")?;
        let frame = usize::try_from(*frame)?;
        if frame == 0
            || frame > ticks.len()
            || row[2] <= 0
            || row[3] <= 0
            || row[6] <= 0
            || row[7] <= 0
            || !matches!(row[5], 0 | 1)
            || windows.insert(frame, row).is_some()
        {
            return Err("invalid oracle environment row".into());
        }
    }
    let first = windows
        .first_key_value()
        .ok_or("empty oracle window environment")?
        .1;
    let display_size = (first[6], first[7]);
    if windows.values().any(|row| (row[6], row[7]) != display_size) {
        return Err("oracle display dimensions changed during the run".into());
    }
    let seed = seed.ok_or("oracle requires the original startup --seed")?;
    let target_visit = visit
        .filter(|&visit| visit > 0)
        .ok_or("oracle requires the native --visit > 0")?;
    fs::create_dir(&out)?;
    let sound = io::BufWriter::new(File::create_new(out.join("sound.tsv"))?);
    execute(
        game,
        Limits::default(),
        None,
        false,
        Output::Oracle(Session {
            seed,
            caption: Vec::new(),
            ticks,
            frame: 0,
            out,
            visit: 0,
            target_visit,
            points: 0,
            sound,
            repeated_advance: None,
            sound_rows: 0,
            environment: windows,
            display_size,
            commands: BufReader::new(io::stdin()),
        }),
    )
}

impl Session {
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
            if number != 0 {
                return Ok(Some(if command.operand(b"CAPTION").is_some() {
                    VisualResult::Text(Vec::new())
                } else {
                    VisualResult::Integer(0)
                }));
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
                return Ok(Some(VisualResult::Integer(0)));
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
        let Some(tick) = self.ticks.get(self.frame) else {
            return Ok(None);
        };
        let pressed = tick.left && (self.frame == 0 || !self.ticks[self.frame - 1].left);
        let (x, y, left) = (tick.x, tick.y, tick.left);
        self.frame += 1;
        if (901..=905).contains(&self.frame) {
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
        // This declaration is the inspected Drapri dialogue task. Other games
        // require their own pinned checkpoint manifest before comparison.
        if (point.site.script, point.index, point.site.offset) != (119, 19, 0x6c) {
            return Ok(true);
        }
        self.visit += 1;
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
        for slot in [1152, 1155, 1156, 6313] {
            writeln!(fields, "{slot}\t1\t{}", variables.integer(184, slot, &[])?)?;
        }
        for slot in [6228, 6231, 6316, 6317] {
            let bytes = variables.bytes(184, slot, &[], 65535)?;
            let end = bytes
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(bytes.len());
            fs::write(out.join(format!("slot-{slot}-raw.bin")), &bytes)?;
            fs::write(out.join(format!("slot-{slot}.bin")), &bytes[..end])?;
            writeln!(fields, "{slot}\t3\t{}", end)?;
        }
        let mut matrix = io::BufWriter::new(File::create_new(out.join("slot-1173-i64le.bin"))?);
        for i in 0..256 {
            for j in 0..256 {
                matrix.write_all(&variables.integer(0, 1173, &[i, j])?.to_le_bytes())?;
            }
        }
        matrix.flush()?;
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
        println!("POINT\t{}", self.points);
        io::stdout().flush()?;
        let mut command = String::new();
        if self.commands.read_line(&mut command)? == 0 {
            return Err(io::Error::other("oracle controller disconnected at WAIT"));
        }
        match command.trim() {
            "stop" => Ok(false),
            command if command.starts_with("continue ") => {
                let visit = command[9..].parse::<u64>().map_err(io::Error::other)?;
                if visit <= self.visit {
                    return Err(io::Error::other("next oracle visit must increase"));
                }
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
        fs::write(
            self.out.join("result.txt"),
            format!(
                "{result:?}\nframes={}\npoints={}\n",
                self.frame, self.points
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            display_size: (1920, 1080),
            commands: BufReader::new(io::stdin()),
        }
    }

    fn close(session: Session) {
        let out = session.out.clone();
        drop(session);
        assert!(out.starts_with(std::env::temp_dir()));
        fs::remove_dir_all(out).unwrap();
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
}
