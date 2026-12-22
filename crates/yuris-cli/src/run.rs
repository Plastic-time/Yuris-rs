use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::OsString;
use std::io::{self, BufRead, BufWriter, Write};
use std::num::NonZeroUsize;
use std::path::Path;

use encoding_rs::SHIFT_JIS;
use yuris_core::vm::{
    Effect, Host, InputFrame, LayerOperation, Limits, Program, SavedImage, Site, SoundAsset, Stop,
    Time, VisualCommand, VisualResult,
};
use yuris_core::ybn::{
    Argument, ArgumentKind, Command, Commands, Config, Labels, Script, ScriptIndex, Variables,
};

use crate::Result;
use crate::ybn::source::{COMMANDS, CONFIG, INDEX, LABELS, Source, VARIABLES, script_id};
mod assets;
mod image_export;
mod layer;
mod movie;
pub(crate) mod oracle;
#[cfg(windows)]
mod play;
mod product;
pub(crate) mod render;
mod save;
#[cfg(windows)]
mod shell;
mod sound;
mod text_font;
mod ymv;
#[cfg(test)]
#[path = "../../yuris-host/tests/support/ymv.rs"]
mod ymv_support;
use assets::Assets;
use render::partial::Partial;

#[cfg(windows)]
pub(crate) use play::play_game;

#[cfg(not(windows))]
pub(crate) fn play_game(_: &Path, _: &[OsString]) -> Result<()> {
    Err("the desktop window currently requires Windows".into())
}

enum Output {
    Text,
    Scan,
    Capture(render::Options),
    Oracle(Box<oracle::Session>),
    #[cfg(windows)]
    Desktop(play::Options),
}

enum Display {
    Capture(Box<render::Capture>),
    #[cfg(windows)]
    Desktop(Box<play::Play>),
}

#[cfg(windows)]
fn select_save_engine(
    game: &Path,
    mut saves: Option<save::Files>,
    output: &Output,
) -> io::Result<Option<save::Files>> {
    let selected = match output {
        Output::Desktop(options) => options.save_engine.as_deref(),
        Output::Oracle(session) => session.save_engine.as_deref(),
        _ => None,
    };
    if let Some(selected) = selected {
        if let Some(store) = &mut saves {
            store.select_engine(game, selected)?;
        } else if matches!(output, Output::Oracle(_)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "oracle --save-engine requires YURIS_SAVE_DIR",
            ));
        }
    }
    Ok(saves)
}

pub(crate) fn preview(game: &Path, options: &[OsString]) -> Result<()> {
    let mut limits = Limits::default();
    let mut trace = false;
    let mut scan = false;
    let mut choices = None;
    let mut options = options.iter();
    while let Some(option) = options.next() {
        match option.to_str() {
            Some("--trace") => trace = true,
            Some("--scan") => scan = true,
            Some("--choices") => {
                let value = options
                    .next()
                    .and_then(|value| value.to_str())
                    .ok_or("--choices requires comma-separated positive integers")?;
                choices = Some(parse_choices(value)?);
            }
            Some("--max-lines") => {
                limits.max_lines = options
                    .next()
                    .and_then(|value| value.to_str()?.parse().ok())
                    .ok_or("--max-lines requires a positive integer")?;
            }
            Some("--idle-limit") => {
                limits.idle_instructions = options
                    .next()
                    .and_then(|value| value.to_str()?.parse().ok())
                    .ok_or("--idle-limit requires a positive integer")?;
            }
            _ => return Err(format!("unknown run option {option:?}").into()),
        }
    }
    if scan && choices.is_some() {
        return Err("--scan cannot be combined with --choices".into());
    }
    execute(
        game,
        limits,
        choices,
        trace,
        if scan { Output::Scan } else { Output::Text },
    )
}

fn parse_choices(value: &str) -> Result<VecDeque<NonZeroUsize>> {
    value
        .split(',')
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| "--choices requires comma-separated positive integers".into())
}

/// The processor count the engine sizes its drawing threads by.
fn processors() -> u32 {
    #[cfg(windows)]
    return yuris_desktop::processor_count();
    #[cfg(not(windows))]
    std::thread::available_parallelism().map_or(1, |count| count.get() as u32)
}

/// Offline captures take the processor count from YURIS_PROCESSORS when it
/// is set, so that their frames can match the machine that recorded the
/// original and do not change from one machine to the next.
fn capture_processors() -> Result<u32> {
    match std::env::var_os("YURIS_PROCESSORS") {
        None => Ok(processors()),
        Some(value) => value
            .to_str()
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| "YURIS_PROCESSORS must be a decimal processor count".into()),
    }
}

fn execute(
    game: &Path,
    limits: Limits,
    choices: Option<VecDeque<NonZeroUsize>>,
    trace: bool,
    mut output: Output,
) -> Result<()> {
    #[cfg(windows)]
    let muted = matches!(&output, Output::Desktop(options) if options.muted);
    let pac = game.join("pac");
    let mut bundle = pac.join("bn.ypf");
    if !bundle.exists() {
        bundle = pac.join("ysbin.ypf");
    }
    let mut source = Source::open(&bundle)?;
    let Source::Packed(archive, members) = &source else {
        return Err("expected a packed script bundle in pac".into());
    };
    let mut remaining = 64 * 1024 * 1024u64;
    for &index in members.values() {
        remaining = remaining
            .checked_sub(archive.entries()[index].unpacked_size.into())
            .ok_or("script bundle exceeds the 64 MiB preview limit")?;
    }

    let command_bytes = source.required(COMMANDS)?;
    let commands = Commands::read_supported(&command_bytes)?;
    let label_bytes = source.required(LABELS)?;
    let labels = Labels::read(&label_bytes)?;
    let variable_bytes = source.required(VARIABLES)?;
    let variables = Variables::read(&variable_bytes)?;
    let index_bytes = source.read(INDEX)?;
    let index = index_bytes.as_deref().map(ScriptIndex::read).transpose()?;
    let config_bytes = source.read(CONFIG)?;
    let config = config_bytes.as_deref().map(Config::read).transpose()?;
    let names = source.scripts();
    let mut scripts = HashMap::new();
    scripts.try_reserve(names.len())?;
    let mut keys = BTreeMap::new();
    for name in &names {
        let id = script_id(name).ok_or("invalid YSTB filename")?;
        scripts.insert(id, source.script(name, &names, &commands, &mut keys)?);
    }
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: index.as_ref(),
    };
    let dimensions = config
        .as_ref()
        .map(|c| (i64::from(c.width), i64::from(c.height)))
        .unwrap_or_default();
    let mut sound = sound::SoundHost::new(config_bytes.as_deref());
    if let Output::Capture(options) = &mut output
        && let Some(partial) = options.sound.take()
    {
        sound.export(partial)?;
    }
    let assets = Assets::new(game)?;
    let behaviors = assets.engine_behaviors(program.version().unwrap_or_default())?;
    sound.play_retry = behaviors.sound_play_retry;
    let movie = movie::MovieHost::new(&assets)?;
    let desktop = match &output {
        #[cfg(windows)]
        Output::Desktop(_) => true,
        _ => false,
    };
    let saves = save::Files::for_run(
        assets.root(),
        program.version(),
        desktop,
        std::env::var_os("YURIS_SAVE_DIR").map(Into::into),
    )?;
    #[cfg(windows)]
    let saves = select_save_engine(assets.root(), saves, &output)?;
    let processors = match &output {
        Output::Capture(_) | Output::Oracle(_) => capture_processors()?,
        _ => processors(),
    };
    let mut oracle = None;
    let mut host = TextHost {
        processors,
        scan: matches!(output, Output::Scan).then(Scan::default),
        stdout: BufWriter::new(io::stdout().lock()),
        stderr: io::stderr().lock(),
        trace,
        choices,
        choices_shown: 0,
        product_code: behaviors.product_code,
        saves,
        assets,
        fonts: text_font::FontState::new(BTreeMap::new()),
        layers: layer::Layers::default(),
        sound,
        ymv: ymv::Global::default(),
        movie,
        dimensions,
        display: match output {
            Output::Text | Output::Scan => None,
            Output::Capture(options) => Some(Display::Capture(Box::new(render::Capture::new(
                options, dimensions,
            )?))),
            Output::Oracle(mut session) => {
                session.caption = config
                    .as_ref()
                    .map_or(b"".as_slice(), |config| config.caption)
                    .to_vec();
                oracle = Some(session);
                Some(Display::Capture(Box::new(render::Capture::oracle(
                    dimensions,
                )?)))
            }
            #[cfg(windows)]
            Output::Desktop(options) => Some(Display::Desktop(Box::new(play::Play::new(
                options,
                dimensions,
                config.map_or(b"".as_slice(), |config| config.caption),
                true,
                program.version().unwrap_or_default(),
            )?))),
        },
        steps: 0,
        words: 0,
        commands: [false; 256],
        stubs: BTreeMap::new(),
        oracle,
    };
    if program.version() == Some(555) && behaviors.sound_play_retry.is_none() {
        host.record_stub(b"SOUND PLAY retry guessed for an unidentified 555 engine");
    }
    #[cfg(windows)]
    if let Some(Display::Desktop(play)) = &host.display
        && let Some(version) = program.version()
    {
        host.sound.start_live(
            version,
            config_bytes.as_deref(),
            game,
            play.sound_window.clone(),
            muted,
        )?;
        host.movie.live = Some(movie::live::LiveMovies::new(
            play.sound_window.movies.clone(),
        ));
    }
    let result = program.run(&mut host, limits);
    #[cfg(windows)]
    let result = if matches!(&host.display, Some(Display::Desktop(play)) if play.movie_cancelled())
    {
        Ok(Stop::Closed)
    } else {
        result
    };
    #[cfg(windows)]
    {
        host.movie.live = None;
        let stopped = host.sound.stop_live();
        if result.is_ok() {
            stopped?;
        }
    }
    if let Some(session) = &mut host.oracle {
        session.finish(&result)?;
        return result.map(|_| ()).map_err(Into::into);
    }
    if let Some(display) = host.display {
        if matches!(display, Display::Capture(_)) {
            for (name, count) in &host.stubs {
                writeln!(host.stderr, "stubbed {}: {count}", name.escape_ascii())?;
            }
        }
        return match display {
            Display::Capture(capture) => {
                let stop = result?;
                let sound = host.sound.finish_output()?;
                capture.finish(stop)?;
                sound.map_or(Ok(()), Partial::keep).map_err(Into::into)
            }
            #[cfg(windows)]
            Display::Desktop(play) => {
                play.finish(host.words);
                for (name, count) in host.stubs {
                    writeln!(host.stderr, "stubbed {}: {count}", name.escape_ascii())?;
                }
                result.map(|_| ()).map_err(Into::into)
            }
        };
    }
    host.stdout.flush()?;
    writeln!(
        host.stderr,
        "executed {} instructions, {} commands, {} dialogue records, {} choices",
        host.steps,
        host.commands.iter().filter(|&&used| used).count(),
        host.words,
        host.choices_shown
    )?;
    if let Some(scan) = &host.scan {
        if let Some(site) = scan.last {
            let command = commands.get(site.opcode).ok_or("unknown last opcode")?;
            writeln!(
                host.stderr,
                "last instruction: {site}\t{}\t{}",
                site.line,
                command.name.escape_ascii()
            )?;
        }
        for (name, (site, words)) in &scan.first_stubs {
            if let Some(site) = site {
                writeln!(
                    host.stderr,
                    "first stub {}: {site} after {words} dialogue records",
                    name.escape_ascii()
                )?;
            } else {
                writeln!(
                    host.stderr,
                    "first stub {}: startup after {words} dialogue records",
                    name.escape_ascii()
                )?;
            }
        }
        if scan.returned_to_title {
            writeln!(host.stderr, "scan returned to title after dialogue")?;
        }
    }
    for (name, count) in host.stubs {
        writeln!(host.stderr, "stubbed {}: {count}", name.escape_ascii())?;
    }
    if let Err(error) = &result
        && let Some(command) = error.unimplemented_command()
    {
        writeln!(host.stderr, "unimplemented {command}: 1")?;
    }
    let reason = match result? {
        Stop::End => "END",
        Stop::LineLimit => "line limit",
        Stop::Choice => "choice awaiting input",
        Stop::ClickWait => "click wait",
        Stop::Frame => "requested frame",
        Stop::Checkpoint => "WAIT checkpoint",
        Stop::Closed => "window closed",
    };
    writeln!(host.stderr, "stopped: {reason}")?;
    Ok(())
}

struct TextHost<O, E> {
    scan: Option<Scan>,
    stdout: O,
    stderr: E,
    trace: bool,
    choices: Option<VecDeque<NonZeroUsize>>,
    choices_shown: usize,
    product_code: Option<i64>,
    saves: Option<save::Files>,
    assets: Assets,
    fonts: text_font::FontState,
    layers: layer::Layers,
    sound: sound::SoundHost,
    ymv: ymv::Global,
    movie: movie::MovieHost,
    dimensions: (i64, i64),
    /// The processor count that sizes 555's drawing workers.
    processors: u32,
    display: Option<Display>,
    steps: usize,
    words: usize,
    commands: [bool; 256],
    stubs: BTreeMap<Vec<u8>, usize>,
    oracle: Option<Box<oracle::Session>>,
}

#[derive(Default)]
struct Scan {
    last: Option<Site>,
    first_stubs: BTreeMap<Vec<u8>, (Option<Site>, usize)>,
    title_words: Option<usize>,
    returned_to_title: bool,
}

impl<O, E> TextHost<O, E> {
    fn graphics_mut(&mut self) -> io::Result<&mut render::graphics::Graphics> {
        match &mut self.display {
            Some(Display::Capture(capture)) => Ok(&mut capture.graphics),
            #[cfg(windows)]
            Some(Display::Desktop(play)) => Ok(&mut play.graphics),
            None => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "image save renderer",
            )),
        }
    }

    fn record_stub(&mut self, name: &[u8]) {
        if let Some(scan) = &mut self.scan
            && !scan.first_stubs.contains_key(name)
        {
            scan.first_stubs
                .insert(name.to_vec(), (scan.last, self.words));
        }
        if let Some(count) = self.stubs.get_mut(name) {
            *count += 1;
        } else {
            self.stubs.insert(name.to_vec(), 1);
        }
    }
}

impl<O: Write, E: Write> Host for TextHost<O, E> {
    #[cfg(windows)]
    fn calendar_source(
        &mut self,
        version: u32,
    ) -> Option<std::rc::Rc<dyn yuris_core::vm::CalendarSource>> {
        matches!(version, 247 | 290 | 481 | 500 | 555)
            .then(|| std::rc::Rc::new(yuris_host::WindowsCalendar) as _)
    }

    fn math(
        &mut self,
        op: yuris_core::math::Operation,
        precision: yuris_core::x87::Precision,
        lhs: yuris_core::math::Operand,
        rhs: f64,
    ) -> yuris_core::math::Result {
        yuris_core::math::Backend::evaluate(&yuris_host::NativeMath, op, precision, lhs, rhs)
    }

    fn menu_definitions(
        &mut self,
        definitions: std::rc::Rc<std::cell::RefCell<yuris_core::vm::MenuDefinitions>>,
    ) {
        #[cfg(windows)]
        if let Some(Display::Desktop(play)) = &mut self.display {
            play.menu_definitions(definitions);
        }
        #[cfg(not(windows))]
        let _ = definitions;
    }

    fn menu_popup(&mut self, menu: yuris_core::vm::MenuSnapshot) -> io::Result<()> {
        #[cfg(windows)]
        if let Some(Display::Desktop(play)) = &mut self.display {
            return play.menu_popup(menu);
        }
        let _ = menu;
        Ok(())
    }

    fn menu_command_slot(&mut self) -> Option<std::rc::Rc<std::cell::Cell<i64>>> {
        #[cfg(windows)]
        if let Some(Display::Desktop(play)) = &self.display {
            return Some(play.menu_command_slot());
        }
        None
    }

    fn system_paths(&mut self, _version: u32) -> io::Result<Option<yuris_core::vm::SystemPaths>> {
        Ok(self.saves.as_ref().and_then(save::Files::system_paths))
    }

    fn save_storage(&mut self) -> Option<&mut dyn yuris_core::vm::SaveStorage> {
        self.saves
            .as_mut()
            .map(|store| store as &mut dyn yuris_core::vm::SaveStorage)
    }

    fn capture_image(&mut self, id: &[u8]) -> io::Result<SavedImage> {
        self.graphics_mut()?.capture_image(id)
    }

    fn restore_image(&mut self, id: &[u8], image: SavedImage) -> io::Result<()> {
        self.graphics_mut()?.restore_image(id, image)
    }

    fn movie_window_state(&mut self, _method: u8, _play: bool, _mci_active: bool) {
        #[cfg(windows)]
        if let Some(Display::Desktop(play)) = &mut self.display {
            play.movie_window_state(_method, _play, _mci_active);
        }
    }
    fn movie_config(&mut self, version: u32) -> yuris_core::vm::MovieConfig {
        #[cfg(windows)]
        if let Some(Display::Desktop(play)) = &mut self.display {
            play.movie_settings(self.movie.settings.as_deref());
        }
        yuris_core::vm::MovieConfig::from_user_settings(
            version,
            self.dimensions.0 as i32,
            self.dimensions.1 as i32,
            self.movie.settings.as_deref(),
        )
    }
    fn movie_file(&mut self, name: &[u8]) -> io::Result<Option<yuris_core::vm::MovieFile>> {
        // The native preflight only asks whether the file opens. A locked or
        // unreadable file is a missing one.
        #[cfg(windows)]
        if let Some(Display::Desktop(play)) = &mut self.display {
            let root = self.assets.root().to_path_buf();
            let name = name.to_vec();
            return movie::live::background(
                &self.movie.opening,
                move || Ok(Assets::new(&root)?.loose_native_file(&name).unwrap_or(None)),
                || play.movie_wait(),
            )
            .map(Option::flatten);
        }
        Ok(self.assets.loose_native_file(name).unwrap_or(None))
    }
    fn movie_event(
        &mut self,
        _version: u32,
        event: yuris_core::vm::MovieEvent<'_>,
    ) -> io::Result<yuris_core::vm::MovieReply> {
        if let yuris_core::vm::MovieEvent::Diagnostic { code, fatal } = event {
            writeln!(self.stderr, "movie diagnostic {code:#x} (fatal={fatal})")?;
        }
        #[cfg(windows)]
        if let (Some(live), Some(Display::Desktop(play))) =
            (&mut self.movie.live, &mut self.display)
        {
            let (backend, rect) = match event {
                yuris_core::vm::MovieEvent::Play { backend, rect, .. }
                | yuris_core::vm::MovieEvent::Prepare { backend, rect, .. } => (backend, rect),
                _ => (
                    yuris_core::vm::MovieBackend::DirectShow,
                    yuris_core::vm::MovieRect::default(),
                ),
            };
            let size = play.movie_target(
                usize::from(backend == yuris_core::vm::MovieBackend::Mci),
                rect,
                true,
            )?;
            let reply = live.event(event, size, || play.movie_wait())?;
            play.movies(live.views())?;
            return Ok(reply);
        }
        self.movie.event(event)
    }
    fn movie_completed(&mut self) -> io::Result<[Option<yuris_core::vm::MovieCompletion>; 2]> {
        #[cfg(any(windows, test))]
        if let Some(live) = &mut self.movie.live {
            #[cfg(windows)]
            if let Some(Display::Desktop(play)) = &mut self.display {
                // MCI retains the actual final picture when its completion stops
                // and clears the producer queues.
                play.present_movies()?;
            }
            return Ok(live.completed());
        }
        Ok([None, None])
    }
    fn movie_codec(&mut self, name: &[u8]) -> io::Result<u8> {
        #[cfg(windows)]
        if let Some(Display::Desktop(play)) = &mut self.display {
            let root = self.assets.root().to_path_buf();
            let name = name.to_vec();
            return movie::live::background(
                &self.movie.opening,
                move || movie::codec(&Assets::new(&root)?, &name),
                || play.movie_wait(),
            )
            .map(|result| result.unwrap_or(0));
        }
        movie::codec(&self.assets, name)
    }
    fn random_seed(&mut self) -> u32 {
        if let Some(session) = &self.oracle {
            return session.seed;
        }
        #[cfg(windows)]
        if matches!(self.display, Some(Display::Desktop(_))) {
            return yuris_desktop::system_time() as u32;
        }
        1
    }

    fn word(&mut self, _site: Site, text: &[u8]) -> io::Result<()> {
        if let Some(display) = &mut self.display {
            match display {
                Display::Capture(capture) => capture.word(),
                #[cfg(windows)]
                Display::Desktop(_) => self.words += 1,
            }
            return Ok(());
        }
        let text = SHIFT_JIS
            .decode_without_bom_handling_and_without_replacement(text)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid Shift-JIS in dialogue")
            })?;
        if self.scan.is_none() {
            writeln!(self.stdout, "{text}")?;
        }
        self.words += 1;
        Ok(())
    }

    fn text_stream(&mut self, _site: Site, text: &[u8]) -> io::Result<()> {
        let graphics = match &mut self.display {
            Some(Display::Capture(capture)) => &mut capture.graphics,
            #[cfg(windows)]
            Some(Display::Desktop(play)) => &mut play.graphics,
            None => return Ok(()),
        };
        graphics.text_window.word(text, &graphics.fonts)
    }

    fn native_text_frame(&mut self, clock_ms: i64, clicked: bool, skip: bool) -> io::Result<u8> {
        match &mut self.display {
            Some(Display::Capture(capture)) => {
                if self.oracle.is_some() {
                    return capture.graphics.native_text_frame(clock_ms, clicked, skip);
                }
                let advance = !capture.line_ready() && capture.graphics.text_window.waiting();
                capture
                    .graphics
                    .native_text_frame(clock_ms, advance || clicked, skip)
            }
            #[cfg(windows)]
            Some(Display::Desktop(play)) => play.native_text_frame(clock_ms, clicked, skip),
            None => Ok(0),
        }
    }

    fn text_stuck(&mut self) -> io::Result<()> {
        match &self.display {
            Some(Display::Capture(capture)) if !capture.counts_frames() => Err(io::Error::other(
                "the text window has no layer to draw on, so the target cannot be reached",
            )),
            _ => Ok(()),
        }
    }

    fn caption_pause_ms(&mut self) -> u32 {
        match &self.display {
            #[cfg(windows)]
            Some(Display::Desktop(play)) => play.take_caption_pause_ms(),
            _ => 0,
        }
    }

    fn caption_pause_enabled(&mut self, enabled: bool) {
        #[cfg(windows)]
        if let Some(Display::Desktop(play)) = &self.display {
            play.caption_pause_enabled(enabled);
        }
        #[cfg(not(windows))]
        let _ = enabled;
    }

    fn instruction(&mut self, site: Site, command: &Command<'_>) -> io::Result<()> {
        if let Some(scan) = &mut self.scan {
            scan.last = Some(site);
        }
        self.steps += 1;
        self.commands[usize::from(site.opcode)] = true;
        if self.trace {
            writeln!(
                self.stderr,
                "{site}\t{}\t{}",
                site.line,
                command.name.escape_ascii()
            )?;
        }
        Ok(())
    }

    fn before_wait(
        &mut self,
        point: yuris_core::vm::WaitCheckpoint,
        variables: &dyn yuris_core::vm::VariableView,
    ) -> io::Result<bool> {
        let Some(session) = &mut self.oracle else {
            return Ok(true);
        };
        let Some(Display::Capture(capture)) = &self.display else {
            return Err(io::Error::other("oracle has no graphics state"));
        };
        session.checkpoint(point, variables, &capture.graphics)
    }

    fn choose(&mut self, site: Site, items: &[&[u8]]) -> io::Result<Option<usize>> {
        if self.scan.is_some() {
            self.choices_shown += 1;
            return Ok((!items.is_empty()).then_some(1));
        }
        if self.display.is_some() && self.choices.as_ref().is_none_or(VecDeque::is_empty) {
            return Ok(None);
        }
        self.stdout.flush()?;
        self.choices_shown += 1;
        writeln!(self.stderr, "choice {} ({site})", self.choices_shown)?;
        for (index, item) in items.iter().enumerate() {
            let (text, _) = SHIFT_JIS.decode_without_bom_handling(item);
            writeln!(self.stderr, "  {}. {text}", index + 1)?;
        }
        if let Some(choices) = &mut self.choices {
            let Some(choice) = choices.pop_front() else {
                return Ok(None);
            };
            if choice.get() > items.len() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "replay choice is out of range",
                ));
            }
            return Ok(Some(choice.get()));
        }
        let mut stdin = io::stdin().lock();
        let mut line = String::new();
        loop {
            write!(self.stderr, "Choose 1–{}: ", items.len())?;
            self.stderr.flush()?;
            if stdin.read_line(&mut line)? == 0 {
                writeln!(self.stderr)?;
                return Ok(None);
            }
            if let Ok(choice) = line.trim().parse::<usize>()
                && (1..=items.len()).contains(&choice)
            {
                return Ok(Some(choice));
            }
            line.clear();
        }
    }

    fn title_menu(&mut self, site: Site) -> io::Result<Option<usize>> {
        if let Some(scan) = &mut self.scan {
            if scan.title_words.is_some_and(|words| self.words > words) {
                scan.returned_to_title = true;
                return Ok(None);
            }
            scan.title_words.get_or_insert(self.words);
        }
        if let Some(Display::Capture(capture)) = &mut self.display {
            if capture.title_ready() {
                return Ok(None);
            }
            if self.choices.is_none() {
                return Ok(Some(1));
            }
        }
        self.choose(site, &[b"New game"])
    }

    fn title_input_ready(&mut self, clock_ms: i64) -> io::Result<bool> {
        match &mut self.display {
            Some(Display::Capture(capture)) => capture.title_input_ready(clock_ms),
            _ => Ok(true),
        }
    }

    fn headless_frame(&mut self, clock_ms: i64) -> io::Result<bool> {
        match &mut self.display {
            Some(Display::Capture(capture)) => capture.headless_frame(clock_ms),
            _ => Ok(false),
        }
    }

    fn script_version(&mut self, version: u32) {
        self.sound.script_version(version);
        let workers = render::draw_workers(self.movie.settings.as_deref(), self.processors);
        if version == 555
            && let Some(session) = &mut self.oracle
        {
            session.draw_workers = Some(workers);
        }
        match &mut self.display {
            Some(Display::Capture(capture)) => {
                capture.script_version(version);
                capture.graphics.set_draw_workers(workers);
            }
            #[cfg(windows)]
            Some(Display::Desktop(play)) => {
                play.script_version(version);
                play.graphics.set_draw_workers(workers);
            }
            None => self.fonts.script_version(version),
        }
    }

    fn sound_enabled(&self) -> bool {
        self.sound.enabled()
    }

    fn sound_play_retry(&self) -> Option<yuris_core::vm::SoundPlayRetry> {
        self.sound.play_retry
    }

    fn file_action_case(&self) -> Option<yuris_core::vm::FileCase> {
        // `run` reads the engine behaviors before the program starts.
        self.assets.known_behaviors()?.file_case
    }

    fn sound_driver(&mut self) -> Option<&mut dyn yuris_core::vm::SoundDriver> {
        #[cfg(windows)]
        {
            self.sound.driver()
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    fn sound_asset(&mut self, name: &[u8]) -> io::Result<SoundAsset> {
        self.sound.asset(&mut self.assets, name)
    }

    fn sound_prepare(&mut self, name: &[u8]) -> io::Result<bool> {
        self.sound.prepare(&mut self.assets, name)
    }

    fn sound_output_enabled(&self) -> bool {
        self.oracle.is_some() || self.sound.output_enabled()
    }

    fn owns_sound_cursor(&self) -> bool {
        self.sound.output_enabled()
    }

    fn sound_output(&mut self, event: yuris_core::vm::SoundOutput<'_>) -> io::Result<()> {
        if let Some(session) = &mut self.oracle {
            session.sound(event)?;
        }
        self.sound.output(event)
    }

    fn sound_output_dispose(&mut self, id: &[u8]) -> io::Result<()> {
        self.sound.dispose_output(id);
        Ok(())
    }

    fn sound_cursor(&mut self, id: &[u8]) -> io::Result<Option<yuris_core::vm::SoundCursor>> {
        Ok(self.sound.cursor(id))
    }

    fn sound_output_read(&mut self, name: &[u8], source: u64, bytes: u64) -> io::Result<bool> {
        self.sound
            .output_read(&mut self.assets, name, source, bytes)
    }

    fn sound_sample(&mut self, name: &[u8], frame: u64, channel: u16) -> io::Result<Option<i16>> {
        self.sound.sample(&mut self.assets, name, frame, channel)
    }

    fn draws(&self) -> bool {
        self.display.is_some()
    }

    fn uses_texture_backend(&self) -> bool {
        match &self.display {
            Some(Display::Capture(capture)) => capture.graphics.uses_texture_backend(),
            #[cfg(windows)]
            Some(Display::Desktop(play)) => play.graphics.uses_texture_backend(),
            None => false,
        }
    }

    fn stop_at_click(&self) -> bool {
        matches!(&self.display, Some(Display::Capture(capture)) if capture.line_ready())
    }

    fn real_time(&self) -> bool {
        if self.oracle.is_some() {
            return true;
        }
        match self.display {
            #[cfg(windows)]
            Some(Display::Desktop(_)) => true,
            _ => false,
        }
    }

    fn poll_time(&mut self) -> io::Result<Option<Time>> {
        if let Some(session) = &self.oracle {
            return Ok(Some(session.time()));
        }
        #[cfg(windows)]
        self.sound.check_live()?;
        match &mut self.display {
            #[cfg(windows)]
            Some(Display::Desktop(play)) => play.poll(),
            _ => Ok(None),
        }
    }

    fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
        if let Some(session) = &mut self.oracle {
            let graphics = match &mut self.display {
                Some(Display::Capture(capture)) => {
                    capture
                        .graphics
                        .present(format_args!("oracle round {}", session.round()))?;
                    Some(&capture.graphics)
                }
                _ => None,
            };
            session.capture_round(graphics)?;
            if !session.complete_round_point(graphics)? {
                return Ok(None);
            }
            return session.next_frame();
        }
        #[cfg(windows)]
        self.sound.check_live()?;
        match &mut self.display {
            #[cfg(windows)]
            Some(Display::Desktop(play)) => play.next_frame(),
            _ => Ok(None),
        }
    }

    fn visual(&mut self, site: Site, command: VisualCommand<'_>) -> io::Result<()> {
        if let Some(session) = &mut self.oracle {
            session.visual(&command)?;
        }
        if command.name == b"ERROR" {
            return match &mut self.display {
                Some(Display::Capture(capture)) => {
                    capture.graphics.command(site, &command, &mut self.assets)
                }
                #[cfg(windows)]
                Some(Display::Desktop(play)) => {
                    play.graphics.command(site, &command, &mut self.assets)
                }
                None => Ok(()),
            };
        }
        self.dimensions = render::graphics::main_canvas(&command, self.dimensions)?;
        match &mut self.display {
            Some(Display::Capture(capture)) => capture.visual(site, command, &mut self.assets),
            #[cfg(windows)]
            Some(Display::Desktop(play)) => play.visual(site, &command, &mut self.assets),
            None => {
                if command.name == b"FONT" {
                    self.fonts.command(&command)?;
                } else if command.name == b"CGACT" && command.operand(b"ID").is_some() {
                    self.fonts.cgact_without_drawing(&command)?;
                }
                Ok(())
            }
        }
    }

    fn visual_query(
        &mut self,
        _site: Site,
        _command: VisualCommand<'_>,
    ) -> io::Result<VisualResult> {
        if let Some(session) = &self.oracle
            && matches!(_command.name, b"WINDOWINFO" | b"CGINFO")
            && let Some(Display::Capture(capture)) = &self.display
            && let Some(answer) = session.query(&_command, &capture.graphics)?
        {
            return Ok(answer);
        }
        if _command.name == b"FONTINFO" {
            return match &mut self.display {
                Some(Display::Capture(capture)) => capture.graphics.fonts.query(&_command),
                #[cfg(windows)]
                Some(Display::Desktop(play)) => play.graphics.fonts.query(&_command),
                None => self.fonts.query(&_command),
            };
        }
        if _command.name == b"CGINFO" && _command.operand(b"COLOR").is_some() {
            let graphics = match &self.display {
                Some(Display::Capture(capture)) => &capture.graphics,
                #[cfg(windows)]
                Some(Display::Desktop(play)) => &play.graphics,
                None => return Err(io::Error::other("CGINFO COLOR requires image state")),
            };
            return graphics.color_query(&_command).map(VisualResult::Integer);
        }
        if _command.name == b"DIALOG" && _command.operand(b"INPUT").is_some() {
            #[cfg(windows)]
            if let Some(Display::Desktop(play)) = &mut self.display {
                return play.query(_site, &_command);
            }
            // A replay accepts the initial edit text without opening a window.
            let text = _command
                .operand(b"DEFSTR")
                .and_then(|operand| operand.text())
                .unwrap_or_default()
                .to_vec();
            return Ok(VisualResult::DialogInput { result: 1, text });
        }
        match &mut self.display {
            #[cfg(windows)]
            Some(Display::Desktop(play)) => play.query(_site, &_command),
            // A replay accepts confirmations, as the other headless runs do.
            _ if _command.name == b"DIALOG" => Ok(VisualResult::Integer(1)),
            _ => Err(io::Error::other("no desktop query host")),
        }
    }

    fn asset_size(&mut self, name: &[u8], folder: bool) -> io::Result<Option<u64>> {
        if !folder
            && matches!(name, b"config.sd" | b"save/config.sd" | b"save\\config.sd")
            && let Some(config) = self
                .oracle
                .as_ref()
                .and_then(|session| session.config.as_ref())
        {
            return Ok(Some(config.len() as u64));
        }
        if let Some(size) = self
            .saves
            .as_ref()
            .and_then(|saves| saves.size(name, folder))
        {
            return size;
        }
        self.assets.size(name, folder)
    }

    fn config_data(&self) -> Option<&[u8]> {
        self.oracle
            .as_ref()
            .and_then(|session| session.config.as_deref())
    }

    fn read_asset(&mut self, name: &[u8], limit: usize) -> io::Result<Vec<u8>> {
        self.assets.read(name, limit)
    }

    fn ymv(
        &mut self,
        version: u32,
        target: Option<yuris_core::vm::YmvTarget<'_>>,
        operation: yuris_core::vm::YmvOperation<'_>,
    ) -> io::Result<Option<yuris_core::vm::YmvInfo>> {
        let graphics = match &mut self.display {
            Some(Display::Capture(capture)) => Some(&mut capture.graphics),
            #[cfg(windows)]
            Some(Display::Desktop(play)) => Some(&mut play.graphics),
            None => None,
        };
        let ymv::Outcome {
            info,
            frame_drawn: _frame_drawn,
        } = self.ymv.command(
            version,
            target,
            operation,
            (&mut self.assets, self.sound.pack_first()),
            graphics,
            &mut self.layers,
        )?;
        #[cfg(windows)]
        if _frame_drawn && let Some(Display::Desktop(play)) = &mut self.display {
            play.invalidate();
        }
        Ok(info)
    }

    fn asset_list(&mut self, folder: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        self.assets.list(folder)
    }

    fn resource_mode(&mut self) -> io::Result<bool> {
        self.assets.resource_mode()
    }

    fn file_action(&mut self, action: yuris_core::vm::FileAction<'_>) -> io::Result<bool> {
        if let yuris_core::vm::FileAction::ExportImage {
            id,
            file,
            format,
            setting,
        } = action
        {
            // Automated outputs never write into their read-only game input.
            // Desktop play uses the game folder unless explicitly redirected.
            #[cfg(windows)]
            let desktop = matches!(self.display, Some(Display::Desktop(_)));
            #[cfg(not(windows))]
            let desktop = false;
            let root = std::env::var_os("YURIS_EXPORT_DIR")
                .map(std::path::PathBuf::from)
                .or_else(|| desktop.then(|| self.assets.root().to_path_buf()));
            let Some(root) = root else { return Ok(false) };
            let game = self.assets.root().to_path_buf();
            let graphics = match &mut self.display {
                Some(Display::Capture(capture)) => &mut capture.graphics,
                #[cfg(windows)]
                Some(Display::Desktop(play)) => &mut play.graphics,
                None => return Ok(false),
            };
            let encode =
                |output: &mut std::fs::File| graphics.export_image(id, output, format, setting);
            // COPY/DELETE already translate the engine's save prefix to
            // this physical store. An exported save image must use it too.
            let result = match self
                .saves
                .as_ref()
                .and_then(|saves| saves.below(file).map(|name| (saves, name)))
            {
                Some((saves, name)) => saves.replace(name, encode),
                None => image_export::write(&game, &root, file, encode),
            };
            if let Err(error) = result {
                writeln!(self.stderr, "FILEACT export diagnostic: {error}")?;
                return Ok(false);
            }
            return Ok(true);
        }
        use yuris_core::vm::FileAction::{OpenFolder, OpenUrl};
        if let OpenUrl(_) | OpenFolder(_) = action {
            #[cfg(windows)]
            if let Some(owner) = shell::owner(self.display.as_ref()) {
                return shell::open(
                    &self.assets,
                    self.saves.as_ref(),
                    action,
                    |target| yuris_desktop::shell_open(owner, target),
                    &mut self.stderr,
                );
            }
            return Ok(false);
        }
        Ok(self
            .saves
            .as_ref()
            .is_some_and(|saves| saves.file_action(action)))
    }

    fn product_code(&mut self) -> io::Result<Option<i64>> {
        Ok(self.product_code)
    }

    fn layer(
        &mut self,
        id: &[u8],
        number: i64,
        command: LayerOperation<'_>,
    ) -> io::Result<Option<i64>> {
        // The render scene owns layer state. CG, CGACT and CGEND already
        // reached it through `visual`.
        if let Some(display) = &self.display {
            return match command {
                LayerOperation::Query(which) => match display {
                    Display::Capture(capture) => capture.layer_query(id, number, which).map(Some),
                    #[cfg(windows)]
                    Display::Desktop(play) => {
                        play.graphics.layer_query(id, number, which).map(Some)
                    }
                },
                _ => Ok(None),
            };
        }
        match command {
            LayerOperation::Change(_)
            | LayerOperation::Copy { .. }
            | LayerOperation::Swap { .. }
            | LayerOperation::Remove => self.record_stub(b"CG drawing"),
            LayerOperation::Ensure | LayerOperation::Query(_) => {}
        }
        self.layers.apply(id, number, command, self.dimensions)
    }

    fn effect(&mut self, command: &Command<'_>, _script: &Script, args: &[Argument]) -> Effect {
        let uses = |name: &[u8]| {
            args.iter().any(|arg| {
                command
                    .arguments
                    .get(usize::from(arg.id))
                    .is_some_and(|definition| definition.name == name)
            })
        };
        let effect = match command.name {
            b"ERROR" | b"CG" | b"CGACT" | b"CGEND" | b"WINDOW" | b"WINDOWEND" | b"SOUND"
            | b"SOUNDEND" | b"YMV" | b"YMVEND" | b"SYSTEM" | b"SAVE" | b"SAVEEND" | b"FILEACT"
            | b"FPS" | b"DEBUGLIST" | b"INPUT" | b"MOUSE" | b"MENU" | b"MENUACT" | b"MENUEND" => {
                Effect::Ignore
            }
            b"DIALOG" if uses(b"LET") => Effect::IntegerResult(1),
            b"DIALOG" => Effect::Ignore,
            b"PRODUCT" if uses(b"COM") => {
                let result = args.iter().find(|arg| {
                    command
                        .arguments
                        .get(usize::from(arg.id))
                        .is_some_and(|definition| definition.name == b"LET")
                });
                match result {
                    Some(arg) if arg.value_type == 3 => Effect::EmptyStringResult,
                    Some(_) => Effect::IntegerResult(0),
                    None => Effect::Ignore,
                }
            }
            b"LOAD" if !uses(b"LET") => Effect::Ignore,
            b"TEXT" if !uses(b"FILE") && !uses(b"LET") => Effect::Ignore,
            // The text session has no cursor, so no layer is under it. The
            // E-ris button code reads -1 as "not over" (Four-leaf compares
            // against -1; euphoria and Maggot compare against thresholds that
            // default to 0, so answering 0 would mark buttons as hovered).
            b"CGINFO" if uses(b"LET") && (uses(b"ONMOUSE") || uses(b"ONMOUSE2")) => {
                Effect::IntegerResult(-1)
            }
            b"CGINFO" | b"SOUNDINFO" | b"YMVINFO" | b"FILEINFO" | b"TEXTINFO" | b"SYSTEMINFO"
            | b"SAVEINFO" | b"LOAD" | b"MENUINFO"
                if uses(b"LET") =>
            {
                if uses(b"MFILE") || uses(b"CAPTION") {
                    Effect::EmptyStringResult
                } else {
                    Effect::IntegerResult(0)
                }
            }
            b"WINDOWINFO" if uses(b"LET") => {
                if uses(b"SX") || uses(b"WSX") {
                    Effect::IntegerResult(self.dimensions.0)
                } else if uses(b"SY") || uses(b"WSY") {
                    Effect::IntegerResult(self.dimensions.1)
                } else if uses(b"CAPTION") {
                    Effect::EmptyStringResult
                } else if uses(b"EXIST") || uses(b"E") || uses(b"ACTIVE") {
                    Effect::IntegerResult(1)
                } else {
                    Effect::IntegerResult(0)
                }
            }
            b"TASKINFO" if uses(b"SCRIPTPOS") && uses(b"LET") => Effect::EmptyStringResult,
            b"TASKINFO" if (uses(b"TEXTLINE") || uses(b"NEXTVOICE")) && uses(b"LET") => {
                Effect::IntegerResult(0)
            }
            b"RETURNCODE" if args.iter().all(|arg| arg.kind == ArgumentKind::Descriptor) => {
                Effect::Ignore
            }
            _ => return Effect::Unsupported,
        };
        self.record_stub(command.name);
        effect
    }
}
