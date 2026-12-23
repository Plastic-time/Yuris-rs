//! Versioned native movie commands and their decode-only host boundary.
use super::{Bytes, Fault, Host, Operands, Place, Program, State, destination_bytes, value};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovieBackend {
    DirectShow,
    Mci,
}
impl MovieBackend {
    fn index(self) -> usize {
        usize::from(self == Self::Mci)
    }

    /// Converts the engine's 0..256 volume to this backend's native units.
    pub fn native_volume(self, raw: i32) -> i32 {
        if self == Self::Mci {
            return raw * 1000 / 256;
        }
        if raw == 0 {
            -10000
        } else {
            ((4000.0 * (f64::from(raw) / 256.0).log10()) as i32).clamp(-10000, 0)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MovieConfig {
    pub width: i32,
    pub height: i32,
    pub method: u8,
}
impl Default for MovieConfig {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            method: 1,
        }
    }
}
impl MovieConfig {
    /// The user-settings reader zero-fills its buffer before a short read.
    /// Missing settings preserve method 1. Version 247 ignores this file.
    pub fn from_user_settings(version: u32, width: i32, height: i32, bytes: Option<&[u8]>) -> Self {
        let mut result = Self {
            width,
            height,
            method: 1,
        };
        if version != 247
            && let Some(bytes) = bytes
        {
            let mut first = [0; 4];
            let n = bytes.len().min(4);
            first[..n].copy_from_slice(&bytes[..n]);
            if let method @ (0 | 1) = u32::from_le_bytes(first) {
                result.method = method as u8;
            }
        }
        result
    }
}

/// A loose resource resolved once by the same path service as images/sound.
/// The VM stores its native name; hosts reopen the resolved location directly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MovieFile {
    pub name: Vec<u8>,
    pub path: PathBuf,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MovieRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovieFailure {
    Missing,
    Unsupported,
    Invalid,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovieReply {
    Done,
    /// Decode-only emulation completes after this many game milliseconds.
    Opened {
        duration_ms: i64,
    },
    /// Playback owns its media clock and reports a generation-bound EOF.
    Started,
    Failed(MovieFailure),
}

#[derive(Clone, Copy, Debug)]
pub enum MovieEvent<'a> {
    Prepare {
        backend: MovieBackend,
        generation: u64,
        file: &'a MovieFile,
        rect: MovieRect,
        volume: i32,
    },
    Play {
        backend: MovieBackend,
        generation: u64,
        file: Option<&'a MovieFile>,
        rect: MovieRect,
        volume: i32,
        reuse: bool,
    },
    Stop {
        backend: MovieBackend,
        generation: u64,
    },
    Release {
        backend: MovieBackend,
        generation: u64,
    },
    Volume {
        backend: MovieBackend,
        raw: i32,
        native: i32,
    },
    Diagnostic {
        code: u32,
        fatal: bool,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovieCompletionReason {
    Complete,
    UserAbort,
    ErrorAbort,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MovieCompletion {
    pub backend: MovieBackend,
    pub generation: u64,
    pub reason: MovieCompletionReason,
}

#[derive(Default)]
struct BackendState {
    file: Option<MovieFile>,
    generation: u64,
    end: Option<i64>,
    remaining: Option<i64>,
    running: bool,
}
pub(super) struct MovieRuntime {
    version: u32,
    config: MovieConfig,
    method: u8,
    play: bool,
    volume: i32,
    rect: MovieRect,
    filename: Option<MovieFile>,
    backends: [BackendState; 2],
    generation: u64,
    started: bool,
    window_state: Option<(u8, bool, bool)>,
}
impl MovieRuntime {
    pub(super) fn new(version: u32, config: MovieConfig) -> Self {
        Self {
            version,
            config,
            method: if version == 247 { 1 } else { config.method },
            play: false,
            volume: 256,
            rect: MovieRect::default(),
            filename: None,
            backends: std::array::from_fn(|_| BackendState::default()),
            generation: 0,
            started: false,
            window_state: None,
        }
    }
    fn backend(&self) -> MovieBackend {
        if self.method == 0 {
            MovieBackend::Mci
        } else {
            MovieBackend::DirectShow
        }
    }
    pub(super) fn publish_window(&mut self, host: &mut impl Host) {
        let state = (
            self.method,
            self.play,
            self.backends[MovieBackend::Mci.index()].file.is_some(),
        );
        if self.window_state != Some(state) {
            host.movie_window_state(state.0, state.1, state.2);
            self.window_state = Some(state);
        }
    }
    fn event(&self, host: &mut impl Host, event: MovieEvent<'_>) -> Result<MovieReply, Fault> {
        host.movie_event(self.version, event).map_err(Fault::Host)
    }
    fn diagnostic(&self, host: &mut impl Host, code: u32, fatal: bool) -> Result<(), Fault> {
        self.event(host, MovieEvent::Diagnostic { code, fatal })?;
        Ok(())
    }
    fn next_generation(&mut self) -> Result<u64, Fault> {
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or(Fault::Invalid("movie generation overflow"))?;
        Ok(self.generation)
    }
    fn release(&mut self, host: &mut impl Host, backend: MovieBackend) -> Result<(), Fault> {
        let generation = self.backends[backend.index()].generation;
        self.event(
            host,
            MovieEvent::Release {
                backend,
                generation,
            },
        )?;
        self.backends[backend.index()] = BackendState {
            generation,
            ..Default::default()
        };
        self.publish_window(host);
        Ok(())
    }
    fn set(&mut self, args: &Decoded<'_>, host: &mut impl Host, now: i64) -> Result<bool, Fault> {
        let result = self.set_inner(args, host, now);
        self.publish_window(host);
        result
    }
    fn set_inner(
        &mut self,
        args: &Decoded<'_>,
        host: &mut impl Host,
        now: i64,
    ) -> Result<bool, Fault> {
        for (name, field) in [
            (b"X".as_slice(), &mut self.rect.x),
            (b"Y", &mut self.rect.y),
            (b"SX", &mut self.rect.width),
            (b"SY", &mut self.rect.height),
        ] {
            if let Some((n, tag)) = args.number(name) {
                *field = assign(*field, n, tag);
            }
        }
        if self.version == 247
            && let Some((method, _)) = args.number(b"METHOD")
        {
            self.method = method as u8;
            self.publish_window(host);
        }
        let backend = self.backend();
        if let Some(raw) = &args.file {
            if args.number(b"X").is_none() {
                self.rect.x = 0;
            }
            if args.number(b"Y").is_none() {
                self.rect.y = 0;
            }
            if args.number(b"SX").is_none() {
                self.rect.width = self.config.width;
            }
            if args.number(b"SY").is_none() {
                self.rect.height = self.config.height;
            }
            let Some(file) = host.movie_file(raw.get()).map_err(Fault::Host)? else {
                if self.version == 555 {
                    return Ok(false);
                }
                self.diagnostic(host, 0x1967c, true)?;
                return Err(Fault::Invalid("MOVIE file was not found"));
            };
            if self.version == 247 && backend == MovieBackend::Mci {
                self.release(host, backend)?;
                let generation = self.next_generation()?;
                let reply = self.event(
                    host,
                    MovieEvent::Prepare {
                        backend,
                        generation,
                        file: &file,
                        rect: self.rect,
                        volume: self.volume,
                    },
                )?;
                // MCIWndCreate returns its window for media it cannot open, so
                // FILE goes on to VOLUME and PLAY either way.
                if matches!(reply, MovieReply::Opened { duration_ms } if duration_ms < 0) {
                    return Err(Fault::Invalid("negative movie duration"));
                }
                self.backends[backend.index()] = BackendState {
                    file: Some(file),
                    generation,
                    ..Default::default()
                };
            } else {
                self.filename = Some(file);
            }
            self.play = false;
            self.publish_window(host);
        }
        if let Some((volume, _)) = args.number(b"VOLUME") {
            self.volume = volume as i32;
            self.event(
                host,
                MovieEvent::Volume {
                    backend,
                    raw: self.volume,
                    native: backend.native_volume(self.volume),
                },
            )?;
        }
        match args.number(b"PLAY").map(|(value, _)| value) {
            Some(0) => {
                self.event(
                    host,
                    MovieEvent::Stop {
                        backend,
                        generation: self.backends[backend.index()].generation,
                    },
                )?;
                self.play = false;
                let slot = &mut self.backends[backend.index()];
                if let Some(end) = slot.end {
                    slot.remaining = Some(end.saturating_sub(now).max(0));
                }
                slot.running = false;
                slot.end = None;
            }
            Some(1) => {
                let reuse = self.version == 247 && backend == MovieBackend::Mci;
                let file = if reuse {
                    self.backends[backend.index()].file.clone()
                } else {
                    self.filename.clone()
                };
                if backend == MovieBackend::DirectShow
                    && file.as_ref().is_none_or(|f| f.name.is_empty())
                {
                    self.diagnostic(host, 0x18c86, false)?;
                    return Ok(true);
                }
                if !reuse {
                    self.release(host, backend)?;
                }
                let generation = self.next_generation()?;
                let reply = self.event(
                    host,
                    MovieEvent::Play {
                        backend,
                        generation,
                        file: file.as_ref(),
                        rect: self.rect,
                        volume: self.volume,
                        reuse,
                    },
                )?;
                if matches!(reply, MovieReply::Opened { .. } | MovieReply::Started) {
                    let end = if let MovieReply::Opened { duration_ms } = reply {
                        if duration_ms < 0 {
                            return Err(Fault::Invalid("negative movie duration"));
                        }
                        let slot = &self.backends[backend.index()];
                        let remaining = if reuse {
                            slot.end
                                .map(|end| end.saturating_sub(now).max(0))
                                .or(slot.remaining)
                                // MCI plays from the start again after its end.
                                .filter(|&remaining| remaining > 0)
                        } else {
                            None
                        };
                        Some(now.saturating_add(remaining.unwrap_or(duration_ms)))
                    } else {
                        None
                    };
                    self.backends[backend.index()] = BackendState {
                        file,
                        generation,
                        end,
                        remaining: end.map(|end| end.saturating_sub(now)),
                        running: true,
                    };
                    self.play = true;
                    self.started = true;
                } else if backend == MovieBackend::Mci && (!reuse || file.is_some()) {
                    // A 247 window without media accepts MCI_PLAY as well.
                    self.play = true;
                } else {
                    if backend == MovieBackend::DirectShow {
                        self.diagnostic(host, 0x18c90, false)?;
                    }
                    return Ok(true);
                }
            }
            _ => {}
        }
        Ok(false)
    }
    fn end(&mut self, host: &mut impl Host) -> Result<(), Fault> {
        let backend = self.backend();
        self.release(host, backend)?;
        self.play = false;
        self.volume = 256;
        if self.version != 247 || backend == MovieBackend::DirectShow {
            self.filename = None;
        }
        self.publish_window(host);
        Ok(())
    }
    fn complete(&mut self, host: &mut impl Host, completion: MovieCompletion) -> Result<(), Fault> {
        let slot = &self.backends[completion.backend.index()];
        if completion.generation != slot.generation || slot.file.is_none() {
            return Ok(());
        }
        if completion.reason == MovieCompletionReason::ErrorAbort {
            // The native notification leaves PLAY and the graph intact.
            // A failed graph must not later acquire our emulated completion.
            let slot = &mut self.backends[completion.backend.index()];
            slot.running = false;
            slot.end = None;
            return Ok(());
        }
        if completion.backend == MovieBackend::DirectShow {
            self.release(host, completion.backend)?;
        } else {
            let slot = &mut self.backends[completion.backend.index()];
            slot.running = false;
            slot.end = None;
            slot.remaining = Some(0);
        }
        self.play = false;
        self.publish_window(host);
        Ok(())
    }
    pub(super) fn advance(&mut self, host: &mut impl Host, now: i64) -> Result<(), Fault> {
        // Every instruction comes here, and hardly any has a movie. Without a
        // file no completion counts.
        if self
            .backends
            .iter()
            .all(|slot| slot.file.is_none() && !slot.running)
        {
            return Ok(());
        }
        let completions = host.movie_completed().map_err(Fault::Host)?;
        if completions.iter().any(Option::is_some) {
            for completion in completions.into_iter().flatten() {
                self.complete(host, completion)?;
            }
        }
        if !self.has_playback() {
            return Ok(());
        }
        for backend in [MovieBackend::DirectShow, MovieBackend::Mci] {
            let slot = &self.backends[backend.index()];
            if slot.running && slot.end.is_some_and(|end| now >= end) {
                self.complete(
                    host,
                    MovieCompletion {
                        backend,
                        generation: slot.generation,
                        reason: MovieCompletionReason::Complete,
                    },
                )?;
            }
        }
        Ok(())
    }
    /// Whether the last command started a movie. Reading it clears it.
    pub(super) fn take_started(&mut self) -> bool {
        std::mem::take(&mut self.started)
    }
    /// Move the end of the movie just started by the time its opening took.
    pub(super) fn delay_start(&mut self, elapsed: i64) {
        let generation = self.generation;
        for slot in &mut self.backends {
            if slot.generation == generation {
                slot.end = slot.end.map(|end| end.saturating_add(elapsed));
            }
        }
    }
    pub(super) fn has_timed_playback(&self) -> bool {
        self.backends.iter().any(|b| b.running && b.end.is_some())
    }
    pub(super) fn has_playback(&self) -> bool {
        self.backends.iter().any(|b| b.running)
    }
}

fn assign(old: i32, value: i64, tag: u8) -> i32 {
    let old = i64::from(old);
    (match tag {
        0 => value,
        1 => old.wrapping_add(value),
        2 => old.wrapping_sub(value),
        3 => old.wrapping_mul(value),
        4 if value != 0 => old / value,
        _ => old,
    }) as i32
}
struct Decoded<'a> {
    file: Option<Bytes<'a>>,
    codec: Option<Bytes<'a>>,
    numbers: Vec<(&'a [u8], i64, u8)>,
    output: Option<(Place, u8)>,
}
impl Decoded<'_> {
    fn number(&self, name: &[u8]) -> Option<(i64, u8)> {
        self.numbers
            .iter()
            .rev()
            .find(|(field, _, _)| *field == name)
            .map(|(_, n, tag)| (*n, *tag))
    }
}
fn decode<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
) -> Result<Decoded<'a>, Fault> {
    let mut result = Decoded {
        file: None,
        codec: None,
        numbers: Vec::new(),
        output: None,
    };
    result
        .numbers
        .try_reserve_exact(input.args.len())
        .map_err(Fault::Allocation)?;
    for argument in input.args {
        let definition = input
            .command
            .arguments
            .get(usize::from(argument.id))
            .ok_or(Fault::Invalid("MOVIE argument index"))?;
        let bytes = destination_bytes(input.script, argument)?;
        if definition.name == b"LET" {
            result.output = Some((
                value::evaluate(state.precision, state.rules, bytes, |place| {
                    program.read(state, input.id, place)
                })?
                .place()?,
                argument.value_type,
            ));
            continue;
        }
        let value = program.evaluate(state, input.id, argument.value_type, bytes)?;
        match definition.name {
            b"FILE" => result.file = Some(value.string()?),
            b"CODEC" => result.codec = Some(value.string()?),
            name => {
                if !matches!(
                    name,
                    b"PLAY" | b"X" | b"Y" | b"SX" | b"SY" | b"VOLUME" | b"METHOD"
                ) {
                    return Err(Fault::Unsupported("MOVIE operand"));
                }
                let number = value.fistp_int()?;
                super::sound::numeric_range(input.script.header.version, definition.flags, number)?;
                result.numbers.push((name, number, argument.assignment));
            }
        }
    }
    Ok(result)
}

pub(super) fn execute<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<bool, Fault> {
    let args = decode(program, state, input)?;
    match input.command.name {
        b"MOVIE" => state.movie.set(&args, host, state.clock_ms),
        b"MOVIEEND" => {
            state.movie.end(host)?;
            Ok(false)
        }
        b"MOVIEINFO" => {
            let value = [
                (b"PLAY".as_slice(), i64::from(state.movie.play)),
                (b"X", i64::from(state.movie.rect.x)),
                (b"Y", i64::from(state.movie.rect.y)),
                (b"SX", i64::from(state.movie.rect.width)),
                (b"SY", i64::from(state.movie.rect.height)),
                (b"VOLUME", i64::from(state.movie.volume)),
            ]
            .into_iter()
            .find(|(name, _)| args.number(name).is_some())
            .map(|(_, value)| value);
            let value = if value.is_some() {
                value
            } else {
                args.codec
                    .as_ref()
                    .map(|name| host.movie_codec(name.get()).map(i64::from))
                    .transpose()
                    .map_err(Fault::Host)?
            };
            if let Some(value) = value {
                super::ymv::write_number(program, state, input.id, args.output.as_ref(), value)?;
            }
            Ok(false)
        }
        _ => Err(Fault::Unsupported("MOVIE command")),
    }
}

#[cfg(test)]
mod tests;
