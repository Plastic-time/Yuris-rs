//! Execution of decoded YBN scripts.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, TryReserveError};
use std::fmt;
use std::io;
use std::num::NonZeroUsize;
use std::rc::Rc;

use crate::ybn::{
    Argument, ArgumentKind, Command, Commands, Expression, Label, Labels, RegisterLayout, Script,
    ScriptIndex, Token, VariableForm, Variables, registers,
};

mod calendar;
mod calls;
mod cells;
mod clocks;
mod config_load;
mod control;
mod file_action;
mod file_text;
#[cfg(test)]
mod headless_tests;
mod interaction;
mod layer;
mod math3d;
#[cfg(test)]
mod math_tests;
mod menu;
mod movie;
mod native;
mod native_text;
mod observation;
mod paths;
mod position;
mod random;
mod realtime;
mod save;
mod saved_tasks;
mod shortcut;
mod slots;
mod sound;
mod storage;
mod tasks;
mod text;
mod value;
mod ymv;
pub use calendar::CalendarSource;
use calls::Parameters;
use clocks::Clocks;
use control::Blocks;
pub use file_action::{FileAction, FileCase, ImageFormat};
use interaction::{Input, Interaction};
pub use layer::{
    CgActPlan, LayerChange, LayerOperation, VisualCommand, VisualOperand, cgact_field,
    cgact_operations,
};
pub use menu::{MenuDefinitions, MenuItem, MenuSnapshot};
pub use movie::{
    MovieBackend, MovieCompletion, MovieCompletionReason, MovieConfig, MovieEvent, MovieFailure,
    MovieFile, MovieRect, MovieReply,
};
use native::Operands;
pub use native_text::{NativeTextActions, NativeTextState};
pub use observation::{VariableView, WaitCheckpoint};
pub use paths::SystemPaths;
use realtime::Live;
pub use realtime::{INPUT_KEYS, InputFrame, Time, any_key};
pub use save::{SaveStorage, SavedImage};
use slots::SlotMap;
pub use sound::{
    SoundAsset, SoundBuffer, SoundCursor, SoundDriver, SoundFile, SoundOutput, SoundPlayRetry,
    SoundPosition, SoundReply, SoundRequest, SoundRuntime, SoundSamplePosition, SoundValue,
};
use storage::{Declarations, Variable};
use tasks::{Context, Scheduler, Task, Visit, Wake};
pub use text::normalize_expression;
use value::{Bytes, Place, Selection, Value, WriteValue};

pub use ymv::{YmvInfo, YmvOperation, YmvTarget};

/// Instructions a run may execute without printing dialogue or answering a
/// choice. The longest stretch measured on the nine samples was 24.8 million
/// (Erewhon's boot), so a script that loops past this is treated as stuck.
pub const IDLE_LIMIT: NonZeroUsize = NonZeroUsize::new(60_000_000).unwrap();

/// Where a run stops on its own.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Stop after this many dialogue records.
    pub max_lines: NonZeroUsize,
    /// Fail after this many instructions without dialogue or a choice.
    pub idle_instructions: NonZeroUsize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_lines: NonZeroUsize::MAX,
            idle_instructions: IDLE_LIMIT,
        }
    }
}
const CALL_LIMIT: usize = 64;

/// Every inspected engine checks the formatted expression's byte length.
const TEXT_EXPRESSION_LIMIT: usize = 0x400;
const FRAME_MS: i64 = 250;
/// Instructions at one headless time before movie polling moves the clock.
const MOVIE_POLL_LIMIT: usize = 64 * 1024;
const MOVIE_POLL_MS: i64 = 16;

pub struct Program<'a> {
    pub scripts: &'a HashMap<u32, Script>,
    pub commands: &'a Commands<'a>,
    pub labels: &'a Labels<'a>,
    pub variables: &'a Variables<'a>,
    pub script_index: Option<&'a ScriptIndex<'a>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Site {
    pub script: u32,
    pub offset: u64,
    pub line: u32,
    pub opcode: u8,
}

impl fmt::Display for Site {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "yst{:05}.ybn:{:#x}", self.script, self.offset)
    }
}

pub enum Effect {
    Unsupported,
    Ignore,
    EmptyStringResult,
    IntegerResult(i64),
}

pub enum VisualResult {
    Unchanged,
    /// The host closed during the query; stop before consuming its result.
    Closed,
    Integer(i64),
    Text(Vec<u8>),
    DialogInput {
        result: i64,
        text: Vec<u8>,
    },
}

pub trait Host {
    fn word(&mut self, site: Site, text: &[u8]) -> io::Result<()>;

    /// Optional local clock for the calendar getter. Absent clocks leave the
    /// declared shadow storage available to deterministic or minimal hosts.
    fn calendar_source(&mut self, _version: u32) -> Option<Rc<dyn CalendarSource>> {
        None
    }

    /// Evaluates a MATH command before its typed destination consumes it.
    fn math(
        &mut self,
        op: crate::math::Operation,
        precision: crate::x87::Precision,
        lhs: crate::math::Operand,
        rhs: f64,
    ) -> crate::math::Result {
        crate::math::Backend::evaluate(&crate::math::Software, op, precision, lhs, rhs)
    }

    /// Optional raw startup path getters. Selection and I/O roots belong to
    /// the host; an unknown natural path is distinct from an empty path.
    fn system_paths(&mut self, _version: u32) -> io::Result<Option<SystemPaths>> {
        Ok(None)
    }

    /// Optional shared storage for the 247, 290 and 555 menu command integer.
    /// Window callbacks write the command's low 16 bits; script LET writes
    /// the complete integer.
    fn menu_command_slot(&mut self) -> Option<Rc<Cell<i64>>> {
        None
    }

    /// Shares the current 247, 290 or 555 definitions for explicit menu
    /// rebuilds.
    fn menu_definitions(&mut self, _definitions: Rc<RefCell<MenuDefinitions>>) {}

    /// Queues an owned 555 context-menu snapshot for the frame tail.
    fn menu_popup(&mut self, _menu: MenuSnapshot) -> io::Result<()> {
        Ok(())
    }

    /// Optional startup snapshot for the fixed config.sd integer matrix.
    fn config_data(&self) -> Option<&[u8]> {
        None
    }

    /// Optional writable save directory. Game asset sources remain read-only.
    fn save_storage(&mut self) -> Option<&mut dyn SaveStorage> {
        None
    }

    /// Copy a bitmap's untransformed RGBA cells, including stored alpha bytes.
    fn capture_image(&mut self, _id: &[u8]) -> io::Result<SavedImage> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "image snapshots",
        ))
    }

    /// Recreate an existing bitmap with native defaults and an opaque flag.
    fn restore_image(&mut self, _id: &[u8], _image: SavedImage) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "image restoration",
        ))
    }

    fn movie_config(&mut self, _version: u32) -> MovieConfig {
        MovieConfig::default()
    }
    /// Native window gates only. Playback remains governed by MovieEvent.
    fn movie_window_state(&mut self, _method: u8, _play: bool, _mci_active: bool) {}
    fn movie_file(&mut self, _name: &[u8]) -> io::Result<Option<MovieFile>> {
        Ok(None)
    }
    fn movie_event(&mut self, _version: u32, _event: MovieEvent<'_>) -> io::Result<MovieReply> {
        Ok(MovieReply::Failed(MovieFailure::Unsupported))
    }
    fn movie_codec(&mut self, _name: &[u8]) -> io::Result<u8> {
        Ok(0)
    }
    /// A completion belongs to the backend generation that produced it.
    fn movie_completed(&mut self) -> io::Result<[Option<MovieCompletion>; 2]> {
        Ok([None; 2])
    }

    /// Raw native text, including inline display controls.
    fn text_stream(&mut self, _site: Site, _text: &[u8]) -> io::Result<()> {
        Ok(())
    }

    /// Advance the built-in text consumer: ready, frame wait, click wait, or
    /// no layer to draw on.
    fn native_text_frame(&mut self, _clock_ms: i64, _clicked: bool, _skip: bool) -> io::Result<u8> {
        Ok(0)
    }

    /// Every task waits for text that has no layer to draw on. Headless only.
    fn text_stuck(&mut self) -> io::Result<()> {
        Ok(())
    }

    /// Modal caption movement accumulated since the previous sample. The
    /// script decides whether the game clock stops for it.
    fn caption_pause_ms(&mut self) -> u32 {
        0
    }

    /// 555 PRODUCT 20011/20012 also gates native sound pause during caption moves.
    fn caption_pause_enabled(&mut self, _enabled: bool) {}

    /// Headless replay uses a repeatable seed. A live host supplies the
    /// engine's timeGetTime seed before executing the first instruction.
    fn random_seed(&mut self) -> u32 {
        1
    }

    fn instruction(&mut self, _site: Site, _command: &Command<'_>) -> io::Result<()> {
        Ok(())
    }

    /// Inspect state before WAIT evaluates its operands or yields. False asks
    /// to stop at this checkpoint. The view cannot change VM variables.
    fn before_wait(
        &mut self,
        _point: WaitCheckpoint,
        _variables: &dyn VariableView,
    ) -> io::Result<bool> {
        Ok(true)
    }

    fn choose(&mut self, _site: Site, _items: &[&[u8]]) -> io::Result<Option<usize>> {
        Ok(None)
    }

    fn title_menu(&mut self, site: Site) -> io::Result<Option<usize>> {
        self.choose(site, &[b"New game"])
    }

    /// Whether the title menu may take input now. `clock_ms` is the VM's
    /// game clock, so a host can tell how long the title has been shown.
    fn title_input_ready(&mut self, _clock_ms: i64) -> io::Result<bool> {
        Ok(true)
    }

    /// Called after the tasks at one virtual timestamp finish, before
    /// headless rendering executes the tasks due at the next timestamp.
    fn headless_frame(&mut self, _clock_ms: i64) -> io::Result<bool> {
        Ok(false)
    }

    fn script_version(&mut self, _version: u32) {}

    /// A headless host can capture the completed scene before advancing it.
    fn stop_at_click(&self) -> bool {
        false
    }

    fn draws(&self) -> bool {
        false
    }

    /// The renderer is following the engine's texture backend.
    fn uses_texture_backend(&self) -> bool {
        false
    }

    /// Real-time input uses the scripts' own button checks and callbacks.
    fn real_time(&self) -> bool {
        false
    }

    /// Pump window messages during long stretches of bytecode. None means
    /// the user closed the application.
    fn poll_time(&mut self) -> io::Result<Option<Time>> {
        Ok(Some(Time::default()))
    }

    /// Present the previous round and wait for the next input sample.
    fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
        Ok(None)
    }

    fn visual(&mut self, _site: Site, _command: VisualCommand<'_>) -> io::Result<()> {
        Ok(())
    }

    fn visual_query(
        &mut self,
        _site: Site,
        command: VisualCommand<'_>,
    ) -> io::Result<VisualResult> {
        if command.name == b"FONTINFO" {
            return Ok(VisualResult::Unchanged);
        }
        Err(io::Error::other("no desktop query host"))
    }

    fn asset_size(&mut self, _name: &[u8], _folder: bool) -> io::Result<Option<u64>> {
        Ok(None)
    }

    fn read_asset(&mut self, _name: &[u8], _limit: usize) -> io::Result<Vec<u8>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no asset source",
        ))
    }

    /// YMV resource and bitmap lifetime. Version 500 owns one global source;
    /// 481 and 555 attach it to the selected CG bitmap. No audio device is used.
    fn ymv(
        &mut self,
        _version: u32,
        _target: Option<YmvTarget<'_>>,
        _operation: YmvOperation<'_>,
    ) -> io::Result<Option<YmvInfo>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no YMV resource host",
        ))
    }

    /// A headless host provides a virtual device. A live host reports whether
    /// initialization succeeded; the game's configuration can disable either.
    fn sound_enabled(&self) -> bool {
        true
    }

    /// Snapshotted when sound state is created. None keeps the version default.
    fn sound_play_retry(&self) -> Option<SoundPlayRetry> {
        None
    }

    /// A live host can service sound independently of window/VM scheduling.
    fn sound_driver(&mut self) -> Option<&mut dyn SoundDriver> {
        None
    }

    /// Whether this host consumes native buffer operations and owns its cursors.
    fn sound_output_enabled(&self) -> bool {
        false
    }

    /// Whether the host, rather than the VM clock, advances playback cursors.
    /// Output hosts retain ownership unless they explicitly only observe calls.
    fn owns_sound_cursor(&self) -> bool {
        self.sound_output_enabled()
    }

    /// An ordered operation from the sound worker. No output device is required.
    fn sound_output(&mut self, _event: SoundOutput<'_>) -> io::Result<()> {
        Ok(())
    }

    /// Prepare PCM for a pending ring write. False is a codec failure; an
    /// I/O error remains a host fault. Successful reads are reused by Write.
    fn sound_output_read(&mut self, _name: &[u8], _source: u64, _bytes: u64) -> io::Result<bool> {
        Ok(true)
    }

    /// Live hosts keep a separate decoder for each buffer, even for one file.
    fn sound_output_read_buffer(
        &mut self,
        _id: &[u8],
        name: &[u8],
        source: u64,
        bytes: u64,
    ) -> io::Result<bool> {
        self.sound_output_read(name, source, bytes)
    }

    /// Reclaim output resources when an object is removed. This is a host
    /// lifetime notification, independent of the native Stop/Release trace.
    fn sound_output_dispose(&mut self, _id: &[u8]) -> io::Result<()> {
        Ok(())
    }

    /// Physical ring position. Output hosts advance this cursor themselves.
    fn sound_cursor(&mut self, _id: &[u8]) -> io::Result<Option<SoundCursor>> {
        Ok(None)
    }

    /// Resolve the native extension and resource-source order and return its
    /// duration without opening an output device.
    fn sound_asset(&mut self, _name: &[u8]) -> io::Result<SoundAsset> {
        Ok(SoundAsset::Missing)
    }

    /// Whether the source can fill a new playback buffer. This runs for every
    /// PLAY, so hosts need not read further than the start of the source.
    fn sound_prepare(&mut self, _name: &[u8]) -> io::Result<bool> {
        Ok(true)
    }

    /// Current logical time and the source mapped to the playback cursor.
    /// The worker samples time; DATA queries sample the cursor independently.
    /// Hosts resolve loop, prefetch and padding boundaries. None selects the
    /// VM's virtual clock and source spans.
    fn sound_position(&mut self, _id: &[u8]) -> io::Result<Option<SoundPosition>> {
        Ok(None)
    }

    /// One source sample normalized to signed 16-bit PCM, before gain/pan.
    fn sound_sample(
        &mut self,
        _name: &[u8],
        _frame: u64,
        _channel: u16,
    ) -> io::Result<Option<i16>> {
        Ok(None)
    }

    fn asset_list(&mut self, _folder: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        Ok(Vec::new())
    }

    /// Native archive or embedded-resource mode. Minimal hosts use loose mode.
    fn resource_mode(&mut self) -> io::Result<bool> {
        Ok(false)
    }

    /// A FILEACT file operation in native order. The host owns the writable
    /// namespace and the shell. False leaves it undone and sends the command
    /// to `effect`. Native API failures, such as a missing source, still
    /// return true.
    fn file_action(&mut self, _action: FileAction<'_>) -> io::Result<bool> {
        Ok(false)
    }

    /// When this engine build's FILEACT lowercases FILE. None when unknown;
    /// EXEC then declines a FILE whose case would matter.
    fn file_action_case(&self) -> Option<FileCase> {
        None
    }

    fn product_code(&mut self) -> io::Result<Option<i64>> {
        Ok(None)
    }

    fn layer(
        &mut self,
        _id: &[u8],
        _number: i64,
        _op: LayerOperation<'_>,
    ) -> io::Result<Option<i64>> {
        Ok(None)
    }

    fn effect(&mut self, _command: &Command<'_>, _script: &Script, _args: &[Argument]) -> Effect {
        Effect::Unsupported
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    End,
    LineLimit,
    Choice,
    /// The host asked to stop at this click wait (see [`Host::stop_at_click`]).
    ClickWait,
    /// The requested headless frame is ready (see [`Host::headless_frame`]).
    Frame,
    /// The host stopped at a read-only WAIT checkpoint.
    Checkpoint,
    Closed,
}

#[derive(Debug)]
pub struct Error {
    instruction: Option<(Site, String)>,
    pub fault: Fault,
}

impl Error {
    pub fn unimplemented_command(&self) -> Option<&str> {
        if matches!(
            self.fault,
            Fault::Unsupported(_) | Fault::Operator(_) | Fault::Token(_)
        ) {
            self.instruction.as_ref().map(|(_, name)| name.as_str())
        } else {
            None
        }
    }
}

#[derive(Debug)]
pub enum Fault {
    Label(String),
    MissingScript(u32),
    Address(u32, u32),
    Unsupported(&'static str),
    Operator(&'static str),
    Token(u8),
    Invalid(&'static str),
    Variable(u16),
    Index { slot: u16, index: i64, length: u32 },
    StepLimit(usize, String),
    CallLimit,
    Allocation(TryReserveError),
    Host(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some((site, command)) = &self.instruction {
            write!(f, "{site} {command}: ")?;
        }
        match &self.fault {
            Fault::Label(name) => write!(f, "missing or ambiguous label {name}"),
            Fault::MissingScript(script) => write!(f, "missing script yst{script:05}.ybn"),
            Fault::Address(script, address) => {
                write!(f, "invalid address {address:#x} in yst{script:05}.ybn")
            }
            Fault::Unsupported(reason) => write!(f, "unsupported {reason}"),
            Fault::Operator(operator) => write!(f, "unsupported operator {operator}"),
            Fault::Token(opcode) => write!(f, "unsupported expression token {opcode:#04x}"),
            Fault::Invalid(reason) => write!(f, "invalid {reason}"),
            Fault::Variable(slot) => write!(f, "unresolved variable {slot}"),
            Fault::Index {
                slot,
                index,
                length,
            } => write!(f, "index {index} of slot {slot} is outside length {length}"),
            Fault::StepLimit(limit, unrecognised) => {
                write!(f, "ran {limit} instructions without dialogue or a choice")?;
                if !unrecognised.is_empty() {
                    write!(f, " (no recognised {unrecognised})")?;
                }
                Ok(())
            }
            Fault::CallLimit => write!(f, "reached the {CALL_LIMIT} call depth limit"),
            Fault::Allocation(error) => write!(f, "cannot allocate VM state: {error}"),
            Fault::Host(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Error {}

/// Slots below this hold registers and system variables in every version.
const FIRST_VARIABLE: u16 = 1000;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Pc {
    script: u32,
    index: usize,
}

#[derive(Default)]
struct Frame<'a> {
    entry: Option<Pc>,
    clicked: bool,
    return_to: Option<Pc>,
    locals: SlotMap<(u32, u16), Variable<'a>>,
    parameters: Parameters<'a>,
    results: Parameters<'a>,
    blocks: Blocks,
}

struct State<'a> {
    labels: HashMap<&'a [u8], Option<&'a Label<'a>>>,
    folded_labels: HashMap<Vec<u8>, Option<&'a Label<'a>>>,
    declarations: Declarations<'a>,
    layout: RegisterLayout,
    precision: crate::x87::Precision,
    rules: value::NumericRules,
    texture_backend: bool,
    text_files: file_text::TextFiles,
    paths: Option<paths::Paths<'a>>,
    calendar: Option<calendar::Calendar>,
    menus: Option<menu::Menus<'a>>,
    saves: save::Saves,
    sound: sound::Sound,
    movie: movie::MovieRuntime,
    word_buffer: text::WordBuffer,
    native_text: NativeTextState,
    /// Requested capture stop, after headless work at this timestamp finishes.
    text_stop: Option<Stop>,
    random: random::Mt19937,
    shared: SlotMap<usize, Variable<'a>>,
    runtime_variables: Option<storage::RuntimeVariables<'a>>,
    local_defaults: HashMap<(u32, u16), Value<'static>>,
    loop_tokens: shortcut::LoopTokens<'a>,
    frame: Frame<'a>,
    clock_ms: i64,
    /// The headless timestamp whose completed scene is still to be published.
    presented_at: i64,
    clocks: Clocks,
    live: Option<Live>,
    /// Key slots a click or a script wrote, with the time of the write.
    keys: HashMap<u16, (i64, i64)>,
    pending_click: Option<i64>,
    current: Task,
    task_visited: bool,
    task_arguments: Parameters<'a>,
    scheduler: Scheduler<'a>,
    callers: Vec<Frame<'a>>,
}

/// The register groups that live in the running task or call frame rather
/// than in YSVR storage.
#[derive(Clone, Copy)]
enum Register {
    Task,
    Parameter,
    Result,
}

/// Which register group, field and cell count a reference selects. Reads and
/// writes both resolve through here so a write lands where a read looks.
fn register(layout: RegisterLayout, place: &Place) -> Option<(Register, u16, usize)> {
    let slot = place.slot;
    if let Some(base) = layout.task_parameters
        && let Some(field) = slot.checked_sub(base).filter(|&n| n < 3)
        && matches!(&place.selection, Selection::Cell(indices) if indices.len() == 1)
    {
        return Some((Register::Task, field, 10));
    }
    [
        (Register::Parameter, layout.parameters),
        (Register::Result, layout.returns),
    ]
    .into_iter()
    .find_map(|(register, base)| {
        let field = slot.checked_sub(base).filter(|&offset| offset < 4)?;
        Some((register, field, layout.slots))
    })
}

fn task_expression_register(layout: RegisterLayout, place: &Place) -> Option<(u16, usize)> {
    if place.slot >= FIRST_VARIABLE
        || layout.task_parameters != Some(67)
        || !matches!(place.prefix, b'@' | b'$' | b'#')
        || place.prefix == b'#'
            && matches!(&place.selection, Selection::Cell(indices) if indices.as_slice() == [0])
    {
        return None;
    }
    match register(layout, place)? {
        (Register::Task, field, count) => Some((field, count)),
        _ => None,
    }
}

impl<'a> State<'a> {
    fn variable_definition(&self, script: u32, slot: u16) -> Result<Option<usize>, Fault> {
        match self
            .runtime_variables
            .as_ref()
            .and_then(|variables| variables.slots.get(&slot))
        {
            Some(variable) => Ok(variable.definition),
            None => self.declarations.find(script, slot),
        }
    }

    fn runtime_variable(&self, slot: u16) -> Result<Option<&Variable<'a>>, Fault> {
        self.runtime_variables
            .as_ref()
            .and_then(|variables| variables.slots.get(&slot))
            .map(|variable| {
                variable
                    .data
                    .as_ref()
                    .ok_or(Fault::Unsupported("untyped variable initializer"))
            })
            .transpose()
    }

    /// Whether the variable that owns a slot was declared float. Only 481
    /// and 555 ask. They activate every row a script can reach, and keep
    /// runtime declarations, in runtime storage.
    fn holds_floats(&self, slot: u16) -> Result<bool, Fault> {
        Ok(self
            .runtime_variable(slot)?
            .is_some_and(Variable::holds_floats))
    }

    /// Without a live host no key is down except the left button of a click.
    fn key_count(&self, slot: u16) -> i64 {
        match self.keys.get(&slot) {
            Some(&(clock, value)) if clock == self.clock_ms => value,
            Some(&(clock, value)) => {
                let elapsed = ((self.clock_ms - clock) / FRAME_MS).max(1);
                value.min(0).saturating_sub(elapsed)
            }
            // The engine has counted a round before the first script runs.
            None => -(self.clock_ms / FRAME_MS).max(1),
        }
    }

    fn timer(&self, index: usize) -> i64 {
        let now = self
            .live
            .as_ref()
            .map_or(self.clock_ms, |live| live.time.elapsed_ms);
        self.clocks.read(index, now)
    }

    fn press_left_button(&mut self) {
        self.keys
            .insert(self.layout.left_button, (self.clock_ms, 1));
    }

    fn registers(&self, register: Register) -> &Parameters<'a> {
        match register {
            Register::Task => &self.task_arguments,
            Register::Parameter => &self.frame.parameters,
            Register::Result => &self.frame.results,
        }
    }

    fn registers_mut(&mut self, register: Register) -> &mut Parameters<'a> {
        match register {
            Register::Task => &mut self.task_arguments,
            Register::Parameter => &mut self.frame.parameters,
            Register::Result => &mut self.frame.results,
        }
    }
}

impl<'a> Program<'a> {
    pub fn run(&self, host: &mut impl Host, limits: Limits) -> Result<Stop, Error> {
        let max_lines = limits.max_lines;
        let entry = |fault| Error {
            instruction: None,
            fault,
        };
        let mut pc = self
            .label_pc(self.label(b"SYSTEM_START").map_err(entry)?)
            .map_err(entry)?;
        let mut script_id = pc.script;
        let mut script = self
            .scripts
            .get(&script_id)
            .ok_or_else(|| entry(Fault::MissingScript(script_id)))?;
        let version = script.header.version;
        host.script_version(version);
        let draws = host.draws();
        let mut layout =
            registers(version).ok_or_else(|| entry(Fault::Unsupported("register layout")))?;
        if draws {
            // The E-ris text tasks read these pairs. The 555 file-scenario
            // task queues its own strings through es.ScenarioAddText.
            layout.word_text = match version {
                290 => Some(59),
                481 => Some(122),
                500 => Some(70),
                555 if self.label(b"es.ScenarioAddText").is_err() => Some(122),
                _ => layout.word_text,
            };
        }
        let mut labels = HashMap::new();
        let mut folded_labels = HashMap::new();
        labels
            .try_reserve(self.labels.labels.len())
            .map_err(|error| entry(Fault::Allocation(error)))?;
        folded_labels
            .try_reserve(self.labels.labels.len())
            .map_err(|error| entry(Fault::Allocation(error)))?;
        let mut scheduler = Scheduler::new(version);
        for label in &self.labels.labels {
            labels
                .entry(label.name)
                .and_modify(|found| *found = None)
                .or_insert(Some(label));
            if label.name.is_ascii() {
                folded_labels
                    .entry(label.name.to_ascii_uppercase())
                    .and_modify(|found| *found = None)
                    .or_insert(Some(label));
            }
        }
        let mut state = State {
            labels,
            folded_labels,
            declarations: Declarations::new(self.variables, self.script_index).map_err(entry)?,
            layout,
            precision: crate::x87::Precision::main_thread(version),
            rules: crate::vm::value::NumericRules::for_version(version),
            // euphoria 500 at 0x41b06a returns zero even with a device.
            texture_backend: version != 500 && host.uses_texture_backend(),
            text_files: file_text::TextFiles::default(),
            calendar: host.calendar_source(version).map(calendar::Calendar::new),
            paths: if matches!(version, 290 | 481 | 500 | 555) {
                host.system_paths(version)
                    .map_err(|error| entry(Fault::Host(error)))?
                    .map(|paths| paths::Paths::new(version, paths))
                    .transpose()
                    .map_err(entry)?
            } else {
                None
            },
            saves: save::Saves::default(),
            menus: menu::Layout::for_version(version)
                .map(|layout| menu::Menus::new(layout, host.menu_command_slot()))
                .transpose()
                .map_err(entry)?,
            sound: sound::Sound::new(version, host.sound_enabled(), host.sound_play_retry())
                .map_err(entry)?,
            movie: movie::MovieRuntime::new(version, host.movie_config(version)),
            word_buffer: text::WordBuffer::default(),
            native_text: NativeTextState::for_version(version)
                .ok_or_else(|| entry(Fault::Invalid("native text layout")))?,
            text_stop: None,
            random: random::Mt19937::new(host.random_seed()),
            shared: SlotMap::default(),
            runtime_variables: matches!(version, 481 | 555)
                .then(storage::RuntimeVariables::default),
            loop_tokens: shortcut::LoopTokens::default(),
            local_defaults: scalar_defaults(self.scripts, self.commands).map_err(entry)?,
            frame: Frame::default(),
            clock_ms: 0,
            presented_at: 0,
            clocks: Clocks::new(version),
            live: if host.real_time() {
                Some(Live::new(version, self.commands.trailing).map_err(entry)?)
            } else {
                None
            },
            keys: HashMap::new(),
            pending_click: None,
            current: scheduler.system(),
            task_arguments: Parameters::default(),
            task_visited: true,
            scheduler,
            callers: Vec::new(),
        };
        if let Some(menus) = &state.menus {
            host.menu_definitions(menus.definitions.clone());
        }
        state.movie.publish_window(host);
        if let Some(live) = &mut state.live {
            let Some(mut input) = host
                .next_frame()
                .map_err(|error| entry(Fault::Host(error)))?
            else {
                return Ok(Stop::Closed);
            };
            input.time = state.clocks.sample(input.time, host.caption_pause_ms());
            state.clock_ms = input.time.game_ms;
            live.advance(input);
        }
        self.activate_variables(&mut state, None).map_err(entry)?;
        self.activate_variables(&mut state, Some(pc.script))
            .map_err(entry)?;
        let mut words = 0;
        let mut interaction = Interaction::new(self, state.layout);
        let mut presentation_wait: Option<(Pc, Bytes<'static>)> = None;
        let definitions: HashSet<_> = self
            .script_index
            .into_iter()
            .flat_map(|index| &index.scripts)
            .filter(|script| {
                script
                    .source_path
                    .split(|byte| matches!(byte, b'/' | b'\\'))
                    .any(|part| part.eq_ignore_ascii_case(b"userdefine"))
            })
            .map(|script| script.id)
            .collect();
        let mut idle = 0usize;
        let mut progress = 0usize;
        let mut round = 0;
        // The instruction that moved the program counter, named when the
        // next position cannot be fetched.
        let mut previous: Option<(Site, &[u8])> = None;
        let after = |previous: Option<(Site, &[u8])>, fault| Error {
            instruction: previous.map(|(site, name)| (site, name.escape_ascii().to_string())),
            fault,
        };
        let (mut steady_at, mut steady) = (state.clock_ms, 0usize);
        loop {
            if draws && state.live.is_none() && state.clock_ms > state.presented_at {
                if host
                    .headless_frame(state.presented_at)
                    .map_err(|error| after(previous, Fault::Host(error)))?
                {
                    return Ok(Stop::Frame);
                }
                state.presented_at = state.clock_ms;
            }
            if pc.script != script_id {
                self.activate_variables(&mut state, Some(pc.script))
                    .map_err(|fault| after(previous, fault))?;
                script_id = pc.script;
                script = self
                    .scripts
                    .get(&script_id)
                    .ok_or_else(|| after(previous, Fault::MissingScript(script_id)))?;
            }
            let Some(instruction) = script.instructions().get(pc.index) else {
                return Err(after(
                    previous,
                    Fault::Invalid("fallthrough at end of script"),
                ));
            };
            let site = Site {
                script: pc.script,
                offset: instruction.offset,
                line: instruction.line,
                opcode: instruction.opcode,
            };
            state.current.source_line = instruction.line;
            let command = self.commands.get(instruction.opcode).ok_or_else(|| Error {
                instruction: Some((site, format!("opcode {}", instruction.opcode))),
                fault: Fault::Invalid("command table for script"),
            })?;
            previous = Some((site, command.name));
            let at = |fault| Error {
                instruction: Some((site, command.name.escape_ascii().to_string())),
                fault,
            };
            let seen = words + interaction.answers();
            let now = state.live.as_ref().map_or(0, |live| live.frame);
            if seen != progress || now != round {
                progress = seen;
                round = now;
                idle = 0;
            }
            if idle == limits.idle_instructions.get() {
                return Err(at(Fault::StepLimit(idle, interaction.unrecognised())));
            }
            idle += 1;
            // A legacy text task can poll the millisecond timer without a
            // WAIT instruction. The headless clock advances during that work.
            if idle == 1 || idle.is_multiple_of(1024) {
                if let Some(live) = &mut state.live {
                    let Some(time) = host.poll_time().map_err(|error| at(Fault::Host(error)))?
                    else {
                        return Ok(Stop::Closed);
                    };
                    let time = state.clocks.sample(time, host.caption_pause_ms());
                    live.time = time;
                    state.clock_ms = time.game_ms;
                } else if draws
                    && version == 290
                    && state.text_stop.is_none()
                    && idle.is_multiple_of(1024)
                {
                    state.clock_ms = state.clock_ms.saturating_add(1);
                    state.presented_at = state.clock_ms;
                }
            }
            // A task can also poll a movie without a WAIT. Only a clock that
            // has stood still for this long is moved: ordinary scripts run
            // thousands of instructions at one time, and an extra millisecond
            // would take their later waits off the frame grid.
            if state.clock_ms != steady_at {
                (steady_at, steady) = (state.clock_ms, 0);
            }
            steady += 1;
            if steady >= MOVIE_POLL_LIMIT
                && steady.is_multiple_of(1024)
                && state.live.is_none()
                && state.text_stop.is_none()
                && state.movie.has_timed_playback()
            {
                state.clock_ms = state.clock_ms.saturating_add(MOVIE_POLL_MS);
                (steady_at, state.presented_at) = (state.clock_ms, state.clock_ms);
            }
            if idle.is_multiple_of(1024) {
                sound::work(&mut state);
            }
            sound::advance(&mut state, host).map_err(at)?;
            state.movie.advance(host, state.clock_ms).map_err(at)?;
            host.instruction(site, command)
                .map_err(|error| at(Fault::Host(error)))?;
            let args = script.arguments(instruction);
            pc.index += 1;
            match command.name {
                b"WORD" => {
                    let [arg] = args else {
                        return Err(at(Fault::Invalid("WORD operands")));
                    };
                    let text = script
                        .argument_bytes(arg)
                        .filter(|_| arg.kind == ArgumentKind::Text)
                        .ok_or_else(|| at(Fault::Invalid("WORD payload")))?;
                    if definitions.contains(&pc.script) {
                        continue;
                    }
                    if state.layout.word_text.is_some() {
                        state.word_buffer.append(text).map_err(at)?;
                    }
                    host.text_stream(site, text)
                        .map_err(|error| at(Fault::Host(error)))?;
                    state.emit_word(host, site, text).map_err(at)?;
                    words += 1;
                    if words == max_lines.get() {
                        return Ok(Stop::LineLimit);
                    }
                }
                b"RETURNCODE" => {
                    if definitions.contains(&pc.script) {
                        continue;
                    }
                    if let Some(arg) = args.first() {
                        state.current.text_line = u32::from(arg.id)
                            | (u32::from(arg.value_type) << 16)
                            | (u32::from(arg.assignment) << 24);
                        state.current.next_voice = arg.size;
                    }
                    if draws {
                        host.visual(
                            site,
                            VisualCommand {
                                name: b"RETURNCODE",
                                operands: Vec::new(),
                            },
                        )
                        .map_err(|error| at(Fault::Host(error)))?;
                    }
                    state.current.text_wait = true;
                    if state.layout.word_text.is_some() {
                        for &flag in state.native_text.returncode().controls() {
                            state.word_buffer.control(flag).map_err(at)?;
                        }
                        if state.native_text.output_mode() == 0 {
                            state.word_buffer.arm_clear();
                        }
                        state
                            .word_buffer
                            .finish(state.current.name.clone())
                            .map_err(at)?;
                    }
                    if state.live.is_none()
                        && state.native_text.output_mode() == 0
                        && host.stop_at_click()
                        && interaction.has_scripted_text_click()
                    {
                        state.scheduler.hold_text(state.current.name.get());
                    }
                    let wake = state.frame_wait(1);
                    let Some(next) = state.switch(pc, Some(wake), host).map_err(at)? else {
                        return Ok(state.stop());
                    };
                    pc = next;
                }
                b"_" => {
                    let [arg] = args else {
                        return Err(at(Fault::Invalid("text expression operands")));
                    };
                    let text = self
                        .evaluate(
                            &state,
                            pc.script,
                            arg.value_type,
                            expression_bytes(script, arg).map_err(at)?,
                        )
                        .and_then(Value::string)
                        .map_err(at)?;
                    let bytes = text.get();
                    let text = &bytes[..bytes
                        .iter()
                        .position(|&byte| byte == 0)
                        .unwrap_or(bytes.len())];
                    if draws && state.layout.word_text.is_some() {
                        state
                            .word_buffer
                            .check_expression_space(text.len())
                            .map_err(at)?;
                    }
                    if text.len() > TEXT_EXPRESSION_LIMIT {
                        return Err(at(Fault::Invalid("text expression length")));
                    }
                    if draws {
                        let native = text::expression_output(text, version).map_err(at)?;
                        if state.layout.word_text.is_some() {
                            state.word_buffer.append(&native).map_err(at)?;
                        }
                        host.text_stream(site, &native)
                            .map_err(|error| at(Fault::Host(error)))?;
                    }
                    let printable = text::printable(text).map_err(at)?;
                    if !printable.is_empty() {
                        state.emit_word(host, site, &printable).map_err(at)?;
                        words += 1;
                        if words == max_lines.get() {
                            return Ok(Stop::LineLimit);
                        }
                    }
                }
                b"GO" | b"GOSUB" => {
                    let target = named_argument(command, args, b"#")
                        .ok_or_else(|| at(Fault::Invalid("jump operand")))?;
                    let value = self
                        .evaluate(
                            &state,
                            pc.script,
                            target.value_type,
                            expression_bytes(script, target).map_err(at)?,
                        )
                        .map_err(at)?;
                    let Value::String(target) = value else {
                        return Err(at(Fault::Invalid("jump operand type")));
                    };
                    let label = state.label(target.get()).map_err(at)?;
                    let destination = self.label_pc(label).map_err(at)?;
                    interaction.visit(destination);
                    if command.name == b"GO" {
                        if args.len() != 1 {
                            return Err(at(Fault::Unsupported("GO parameters")));
                        }
                        state.frame.blocks.for_jump(
                            pc.script == destination.script,
                            label.if_depth,
                            label.loop_depth,
                        );
                        state.frame.blocks.leave_exited(destination.index);
                        pc = destination;
                        continue;
                    }
                    let parameters = self
                        .call_parameters(&state, script, pc.script, command, args, false)
                        .map_err(at)?;
                    self.activate_variables(&mut state, Some(destination.script))
                        .map_err(at)?;
                    interaction
                        .entered(destination, state.layout, &parameters)
                        .map_err(at)?;
                    state.call(pc, destination, parameters).map_err(at)?;
                    pc = destination;
                }
                b"RETURN" => {
                    let results = self
                        .call_parameters(&state, script, pc.script, command, args, true)
                        .map_err(at)?;
                    interaction.returned(&state.frame);
                    if let Some(text) = interaction
                        .narrative(&state.frame, state.layout)
                        .map_err(at)?
                    {
                        state.emit_word(host, site, text.get()).map_err(at)?;
                        words += 1;
                        if words == max_lines.get() {
                            return Ok(Stop::LineLimit);
                        }
                    }
                    if let Some(caller) = state.frame.return_to {
                        pc = caller;
                        state.frame = state
                            .callers
                            .pop()
                            .ok_or_else(|| at(Fault::Invalid("call stack")))?;
                        state.frame.results = results;
                    } else if let Some(next) = state.switch(pc, None, host).map_err(at)? {
                        pc = next;
                    } else {
                        return Ok(state.stop());
                    }
                }
                b"END" if args.is_empty() => return Ok(state.stop()),
                b"END" if state.live.is_some() && args.len() == 1 => {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    if input.argument(b"RESTART").is_some() {
                        if input.int(self, &state, b"RESTART", 0).map_err(at)? == 0 {
                            return Ok(Stop::End);
                        }
                        return Err(at(Fault::Unsupported(
                            "END RESTART with a nonzero argument",
                        )));
                    }
                    return Err(at(Fault::Unsupported("END operand")));
                }
                b"IF" | b"ELSE" => {
                    if command.name == b"ELSE" && args.is_empty() {
                        continue;
                    }
                    let [condition, alternative, end] = args else {
                        return Err(at(Fault::Invalid("conditional operands")));
                    };
                    if alternative.kind != ArgumentKind::Branch {
                        return Err(at(Fault::Invalid("conditional alternative")));
                    }
                    let end = match (command.name, end.branch_target()) {
                        (b"ELSE", None) => state.frame.blocks.if_end().map_err(at)?,
                        (_, Some(address)) => {
                            instruction_index(script, pc.script, address).map_err(at)?
                        }
                        _ => return Err(at(Fault::Invalid("IF end target"))),
                    };
                    if command.name == b"IF" {
                        state
                            .frame
                            .blocks
                            .enter_if(instruction.index as usize, end)
                            .map_err(at)?;
                    } else if state.frame.blocks.if_end().map_err(at)? != end {
                        return Err(at(Fault::Invalid("ELSE end address")));
                    }
                    let value = self
                        .evaluate(
                            &state,
                            pc.script,
                            condition.value_type,
                            expression_bytes(script, condition).map_err(at)?,
                        )
                        .map_err(at)?;
                    if value.int_at(state.rules).map_err(at)? == 0 {
                        pc.index = match alternative.branch_target() {
                            Some(address) => {
                                instruction_index(script, pc.script, address).map_err(at)?
                            }
                            None => end,
                        };
                    }
                }
                b"IFEND" if args.is_empty() => {
                    state
                        .frame
                        .blocks
                        .leave_if(instruction.index as usize)
                        .map_err(at)?;
                }
                b"IFBLEND" if args.is_empty() => {
                    pc.index = state.frame.blocks.if_end().map_err(at)?;
                }
                b"IFBREAK" | b"IFCONTINUE" | b"LOOPBREAK" | b"LOOPCONTINUE" => {
                    let level = match named_argument(command, args, b"LV") {
                        Some(arg) => self
                            .evaluate(
                                &state,
                                pc.script,
                                arg.value_type,
                                expression_bytes(script, arg).map_err(at)?,
                            )
                            .and_then(|value| value.int_at(state.rules))
                            .map_err(at)?,
                        None if args.is_empty() => 1,
                        _ => return Err(at(Fault::Invalid("control LV operand"))),
                    };
                    let restart = command.name.ends_with(b"CONTINUE");
                    pc.index = if command.name.starts_with(b"IF") {
                        state.frame.blocks.route_if(level, restart)
                    } else {
                        state.frame.blocks.route_loop(level, restart)
                    }
                    .map_err(at)?;
                    state.frame.blocks.leave_exited(pc.index);
                }
                b"LOOP" => {
                    let end = args
                        .iter()
                        .find_map(Argument::branch_target)
                        .ok_or_else(|| at(Fault::Invalid("LOOP end target")))?;
                    let end = instruction_index(script, pc.script, end).map_err(at)?;
                    let count = match args.iter().find(|arg| arg.kind == ArgumentKind::Expression) {
                        Some(arg) => self
                            .evaluate(
                                &state,
                                pc.script,
                                arg.value_type,
                                expression_bytes(script, arg).map_err(at)?,
                            )
                            .and_then(|value| value.int_at(state.rules))
                            .map_err(at)?,
                        None => -1,
                    };
                    let start = instruction.index as usize;
                    if state.live.is_some()
                        && state.frame.blocks.can_enter(start, end)
                        && let Some(next) = shortcut::counted(
                            self, &mut state, script, pc.script, start, end, count,
                        )
                        .or_else(|| {
                            shortcut::assignments(
                                self, &mut state, script, pc.script, start, end, count,
                            )
                        })
                    {
                        pc.index = next;
                        continue;
                    }
                    pc.index = state
                        .frame
                        .blocks
                        .enter_loop(start, end, count)
                        .map_err(at)?;
                    if state.live.is_some() {
                        if count == -1 {
                            shortcut::skip_zero_cells(
                                self, &mut state, script, pc.script, start, end,
                            );
                        } else {
                            shortcut::skip_idle_turns(
                                self, &mut state, script, pc.script, start, end,
                            )
                            .or_else(|| {
                                shortcut::skip_false_turns(
                                    self, &mut state, script, pc.script, start, end,
                                )
                            });
                        }
                    }
                }
                b"LOOPEND" if args.is_empty() => {
                    pc.index = state
                        .frame
                        .blocks
                        .next_iteration(instruction.index as usize)
                        .map_err(at)?;
                    let end = instruction.index as usize;
                    if state.live.is_some() {
                        if let Some(start) = state.frame.blocks.endless(end) {
                            shortcut::skip_zero_cells(
                                self, &mut state, script, pc.script, start, end,
                            );
                        } else if pc.index <= end {
                            let start = pc.index - 1;
                            shortcut::skip_idle_turns(
                                self, &mut state, script, pc.script, start, end,
                            )
                            .or_else(|| {
                                shortcut::skip_false_turns(
                                    self, &mut state, script, pc.script, start, end,
                                )
                            });
                        }
                    }
                }
                b"LET" | b"INT" | b"FLT" | b"STR" | b"VAR" => {
                    let [destination, value] = args else {
                        return Err(at(Fault::Unsupported("assignment operand layout")));
                    };
                    let place = self
                        .destination(
                            &state,
                            pc.script,
                            destination_bytes(script, destination).map_err(at)?,
                        )
                        .map_err(at)?;
                    // The 481 and 555 LET handlers evaluate the value for an
                    // ordinary variable whose record has type 2 on the
                    // floating stack, whatever the value's type (Erewhon
                    // 0x44635b, Drapri table 0x872608). Compound operators
                    // follow the same path.
                    let floating = command.name == b"LET"
                        && matches!(script.header.version, 481 | 555)
                        && place.slot >= 1000
                        && place.selection != Selection::Array
                        && state.holds_floats(place.slot).map_err(at)?;
                    let lane = if floating {
                        value::Lane::Float
                    } else {
                        value::Lane::for_type(value.value_type)
                    };
                    let value = self
                        .evaluate_on(
                            &state,
                            pc.script,
                            value.value_type,
                            lane,
                            expression_bytes(script, value).map_err(at)?,
                        )
                        .map_err(at)?;
                    self.assign(
                        &mut state,
                        pc.script,
                        place,
                        value,
                        command.name,
                        destination.assignment,
                    )
                    .map_err(at)?;
                }
                b"WAIT" => {
                    let point = WaitCheckpoint {
                        site,
                        index: instruction.index,
                        game_ms: state.clock_ms,
                    };
                    if !host
                        .before_wait(
                            point,
                            &observation::Reader {
                                program: self,
                                state: &state,
                            },
                        )
                        .map_err(Fault::Host)
                        .map_err(at)?
                    {
                        return Ok(Stop::Checkpoint);
                    }
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    if state.live.is_some() {
                        let frames = input.int(self, &state, b"FRAME", 0).map_err(at)?;
                        let millis = if frames == 0 {
                            input.int(self, &state, b"TIME", 0).map_err(at)?
                        } else {
                            0
                        };
                        let Some(wake) = state.live_wait(frames, millis).map_err(at)? else {
                            continue;
                        };
                        let Some(next) = state.switch(pc, Some(wake), host).map_err(at)? else {
                            return Ok(state.stop());
                        };
                        pc = next;
                        continue;
                    }
                    let wait = Pc {
                        script: pc.script,
                        index: instruction.index as usize,
                    };
                    if state.text_stop.is_none()
                        && presentation_wait
                            .as_ref()
                            .is_some_and(|(checkpoint, task)| {
                                *checkpoint == wait && task.get() == state.current.name.get()
                            })
                    {
                        let Some(next) = state.stop_after_scene(pc, host).map_err(at)? else {
                            return Ok(state.stop());
                        };
                        pc = next;
                        continue;
                    }
                    let action = if presentation_wait.is_some() || state.text_stop.is_some() {
                        Input::None
                    } else {
                        interaction
                            .input(wait, &mut state.frame, state.clock_ms, site, host)
                            .map_err(at)?
                    };
                    let click = match action {
                        Input::Click(destination, option) => {
                            Some((destination, Value::Integer(option as i64)))
                        }
                        Input::Button(destination, slot) => Some((
                            destination,
                            self.read(
                                &state,
                                destination.script,
                                &Place {
                                    slot,
                                    prefix: b'@',
                                    selection: Selection::Scalar,
                                },
                            )
                            .map_err(at)?,
                        )),
                        Input::Stop => return Ok(Stop::Choice),
                        Input::None => None,
                    };
                    if let Some((destination, button)) = click {
                        let mut parameters = Parameters::default();
                        parameters
                            .put(b"PINT", b"P", state.layout, state.rules, button)
                            .map_err(at)?;
                        self.activate_variables(&mut state, Some(destination.script))
                            .map_err(at)?;
                        state.call(pc, destination, parameters).map_err(at)?;
                        pc = destination;
                        continue;
                    }
                    if state.text_stop.is_none()
                        && presentation_wait.is_none()
                        && let Some(advance) = interaction
                            .advance(&mut state.frame, wait, state.layout)
                            .map_err(at)?
                    {
                        if host.stop_at_click() {
                            if !advance.pending_presentation {
                                let Some(next) = state.stop_after_scene(pc, host).map_err(at)?
                                else {
                                    return Ok(state.stop());
                                };
                                pc = next;
                                continue;
                            }
                            // The text task has queued the window state. Let
                            // the scene loop apply it before taking the frame.
                            presentation_wait = Some((wait, state.current.name.clone()));
                        } else {
                            state
                                .call(pc, advance.callback, advance.arguments)
                                .map_err(at)?;
                            pc = advance.callback;
                            continue;
                        }
                    }
                    let request_button = state.text_stop.is_none()
                        && presentation_wait.is_none()
                        && interaction.requests_button(wait)
                        && !(interaction.requests_movie_button(wait) && state.movie.has_playback());
                    if request_button && host.stop_at_click() {
                        let Some(next) = state.stop_after_scene(pc, host).map_err(at)? else {
                            return Ok(state.stop());
                        };
                        pc = next;
                        continue;
                    }
                    let frames = input.int(self, &state, b"FRAME", 1).map_err(at)?.max(1);
                    let ms = input
                        .int(self, &state, b"TIME", frames.saturating_mul(FRAME_MS))
                        .map_err(at)?
                        .max(1);
                    let framed = input.argument(b"TIME").is_none();
                    let wake = state.clock_ms.saturating_add(ms);
                    if !state.frame.clicked && request_button {
                        state.pending_click =
                            Some(state.pending_click.map_or(wake, |old| old.min(wake)));
                        state.frame.clicked = true;
                    }
                    let Some(next) = state
                        .switch(
                            pc,
                            Some(Wake {
                                millis: wake,
                                frames: if framed { frames as u64 } else { 0 },
                            }),
                            host,
                        )
                        .map_err(at)?
                    else {
                        return Ok(state.stop());
                    };
                    pc = next;
                }
                b"TASK" => {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    let next = self.task(&mut state, pc, &input, host).map_err(at)?;
                    let Some(next) = next else {
                        return Ok(state.stop());
                    };
                    pc = next;
                }
                b"TASKEND" => {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    let id = self.task_id(&state, &input).map_err(at)?;
                    if id.get().eq_ignore_ascii_case(b"SYSTEM") {
                        return Err(at(Fault::Invalid("TASKEND of the system task")));
                    }
                    if id.get().eq_ignore_ascii_case(state.current.name.get()) {
                        let Some(next) = state.switch(pc, None, host).map_err(at)? else {
                            return Ok(state.stop());
                        };
                        pc = next;
                    } else if state.scheduler.get(id.get()).is_some() {
                        state.scheduler.remove(id.get());
                    } else {
                        return Err(at(Fault::Invalid("task does not exist")));
                    }
                }
                b"TASKINFO" => {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    self.task_info(&mut state, pc, &input).map_err(at)?;
                }
                b"VARACT" | b"VARINFO" | b"MATH" | b"MATH3D" => {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    match command.name {
                        b"MATH" => native::math(self, &mut state, &input, host),
                        b"MATH3D" => math3d::execute(self, &mut state, &input),
                        _ => native::variables(self, &mut state, &input),
                    }
                    .map_err(at)?;
                }
                b"SYSTEMINFO"
                    if named_argument(command, args, b"SCRIPTNUM").is_some()
                        || named_argument(command, args, b"SCRIPTFILE").is_some()
                        || named_argument(command, args, b"TEXTNUM").is_some() =>
                {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    let index = self
                        .script_index
                        .ok_or_else(|| at(Fault::Invalid("missing script list")))?;
                    let value = if input.argument(b"SCRIPTNUM").is_some() {
                        Value::Integer(index.scripts.len() as i64)
                    } else if input.argument(b"TEXTNUM").is_some() {
                        let number = input.int(self, &state, b"NO", 0).map_err(at)?;
                        let entry = usize::try_from(number)
                            .ok()
                            .and_then(|n| n.checked_sub(1))
                            .and_then(|n| index.scripts.get(n));
                        Value::Integer(entry.and_then(|entry| entry.texts).map_or(0, i64::from))
                    } else {
                        let number = input.int(self, &state, b"NO", 1).map_err(at)?;
                        let slot = usize::try_from(number).ok().and_then(|n| n.checked_sub(1));
                        let entry = slot.and_then(|n| index.scripts.get(n));
                        Value::String(Bytes::Borrowed(
                            entry.map_or(b"".as_slice(), |s| s.source_path),
                        ))
                    };
                    input.let_value(self, &mut state, value).map_err(at)?;
                }
                b"LABELINFO" => {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    if input.argument(b"EXIST").is_none() {
                        return Err(at(Fault::Unsupported("LABELINFO query")));
                    }
                    let label = input
                        .value(self, &state, b"#")
                        .and_then(Value::string)
                        .map_err(at)?;
                    let present = state.label(label.get()).is_ok();
                    input
                        .let_value(self, &mut state, Value::Integer(i64::from(present)))
                        .map_err(at)?;
                }
                b"CGINFO"
                    if state.live.is_none()
                        && state.layout.slots == 8
                        && (named_argument(command, args, b"ONMOUSE").is_some()
                            || named_argument(command, args, b"ONMOUSE2").is_some()) =>
                {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    let id = input
                        .value(self, &state, b"ID")
                        .and_then(Value::string)
                        .map_err(at)?;
                    let number = input.int(self, &state, b"NO", 0).map_err(at)?;
                    let hit = interaction
                        .mouse(
                            site,
                            id.get(),
                            number,
                            state.text_stop.is_none(),
                            host,
                            |script, place| self.read(&state, script, place),
                        )
                        .map_err(at)?;
                    let Some(hit) = hit else {
                        return Ok(Stop::Choice);
                    };
                    if hit {
                        state.press_left_button();
                    }
                    let result = match (hit, input.argument(b"ONMOUSE2").is_some()) {
                        (false, _) => -1,
                        (true, false) => 0,
                        (true, true) => 255,
                    };
                    input
                        .let_value(self, &mut state, Value::Integer(result))
                        .map_err(at)?;
                }
                b"FILEINFO"
                    if named_argument(command, args, b"EXIST").is_some()
                        || named_argument(command, args, b"SIZE").is_some() =>
                {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    let folder = input.argument(b"FOLDER").is_some();
                    let field = [b"FOLDER".as_slice(), b"FILE", b"CGFILE", b"SOUNDFILE"]
                        .into_iter()
                        .find(|name| input.argument(name).is_some())
                        .ok_or_else(|| at(Fault::Unsupported("FILEINFO path operand")))?;
                    let path = input
                        .value(self, &state, field)
                        .and_then(Value::string)
                        .map_err(at)?;
                    let mut size = host
                        .asset_size(path.get(), folder)
                        .map_err(|error| at(Fault::Host(error)))?;
                    if size.is_none() && field == b"CGFILE" {
                        let path = Bytes::Borrowed(b"cg/").join(&path).map_err(at)?;
                        size = host
                            .asset_size(path.get(), false)
                            .map_err(|error| at(Fault::Host(error)))?;
                    }
                    let answer = if input.argument(b"EXIST").is_some() {
                        i64::from(size.is_some())
                    } else {
                        size.and_then(|n| i64::try_from(n).ok()).unwrap_or(0)
                    };
                    input
                        .let_value(self, &mut state, Value::Integer(answer))
                        .map_err(at)?;
                }
                b"TEXT"
                    if state.layout.file_text.is_some()
                        && named_argument(command, args, b"FILE").is_some() =>
                {
                    file_text::load(
                        self,
                        &mut state,
                        &Operands {
                            script,
                            id: pc.script,
                            command,
                            args,
                        },
                        host,
                    )
                    .map_err(at)?;
                }
                b"TEXT" => {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    if input.argument(b"LET").is_some() {
                        return Err(at(Fault::Unsupported("command or operands")));
                    }
                    let visual = layer::visual(self, &state, &input).map_err(at)?;
                    let actions = if version == 247 {
                        state.native_text.apply_247(&visual)
                    } else {
                        state.native_text.apply(&visual)
                    };
                    if state.layout.word_text.is_some() {
                        for &flag in actions.controls() {
                            state.word_buffer.control(flag).map_err(at)?;
                        }
                        if actions.clear {
                            if version == 247 {
                                state.word_buffer.clear_if_armed();
                            } else {
                                state.word_buffer.clear();
                            }
                        }
                    }
                    if draws {
                        host.visual(site, visual)
                            .map_err(|error| at(Fault::Host(error)))?;
                    }
                    // CLICK yields one frame. It does not wait for the text:
                    // the engines only return -1 (481 0x45513b, 247 0x42997f).
                    if actions.suspend {
                        let wake = state.frame_wait(1);
                        let Some(next) = state.switch(pc, Some(wake), host).map_err(at)? else {
                            return Ok(state.stop());
                        };
                        pc = next;
                    }
                }
                b"SOUND" | b"SOUNDEND" | b"SOUNDINFO" => {
                    sound::execute(
                        self,
                        &mut state,
                        &Operands {
                            script,
                            id: pc.script,
                            command,
                            args,
                        },
                        host,
                    )
                    .map_err(at)?;
                }
                b"YMV" | b"YMVEND" | b"YMVINFO" => {
                    ymv::execute(
                        self,
                        &mut state,
                        &Operands {
                            script,
                            id: pc.script,
                            command,
                            args,
                        },
                        host,
                    )
                    .map_err(at)?;
                }
                b"MOVIE" | b"MOVIEEND" | b"MOVIEINFO" => {
                    let yielded = movie::execute(
                        self,
                        &mut state,
                        &Operands {
                            script,
                            id: pc.script,
                            command,
                            args,
                        },
                        host,
                    )
                    .map_err(at)?;
                    // Opening can take seconds. The media clock starts after it.
                    if state.movie.take_started()
                        && let Some(live) = &mut state.live
                    {
                        let Some(time) = host.poll_time().map_err(|e| at(Fault::Host(e)))? else {
                            return Ok(Stop::Closed);
                        };
                        let time = state.clocks.sample(time, host.caption_pause_ms());
                        live.time = time;
                        state
                            .movie
                            .delay_start(time.game_ms.saturating_sub(state.clock_ms));
                        state.clock_ms = time.game_ms;
                    }
                    if yielded {
                        let wake = state.frame_wait(1);
                        let Some(next) = state.switch(pc, Some(wake), host).map_err(at)? else {
                            return Ok(state.stop());
                        };
                        pc = next;
                    }
                }
                b"MENU" | b"MENUINFO" | b"MENUEND" | b"MENUACT"
                    if state
                        .menus
                        .as_ref()
                        .is_some_and(|menus| menus.owns(command.name)) =>
                {
                    menu::execute(
                        self,
                        &mut state,
                        &Operands {
                            script,
                            id: pc.script,
                            command,
                            args,
                        },
                        host,
                    )
                    .map_err(at)?;
                }
                b"DEBUGLIST" => {}
                b"ERROR" => {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    let visual = layer::visual(self, &state, &input).map_err(at)?;
                    host.visual(site, visual)
                        .map_err(|error| at(Fault::Host(error)))?;
                }
                // Replays use the virtual clock; physical pacing is desktop-only.
                b"FPS" if state.live.is_none() => {}
                _ => {
                    let input = Operands {
                        script,
                        id: pc.script,
                        command,
                        args,
                    };
                    let font_info = command.name == b"FONTINFO";
                    if matches!(command.name, b"SAVE" | b"LOAD" | b"SAVEEND") {
                        match save::execute(self, &mut state, &input, host).map_err(at)? {
                            save::Outcome::Unhandled => {}
                            save::Outcome::Continue => continue,
                            save::Outcome::Yield => {
                                state.task_visited = true;
                                let wake = if state.live.is_some() {
                                    state.now()
                                } else {
                                    state.frame_wait(1)
                                };
                                let Some(next) = state.switch(pc, Some(wake), host).map_err(at)?
                                else {
                                    return Ok(state.stop());
                                };
                                pc = next;
                                continue;
                            }
                        }
                    }
                    if command.name == b"LOAD"
                        && config_load::load(self, &mut state, &input, host).map_err(at)?
                    {
                        continue;
                    }
                    let dialog_input =
                        command.name == b"DIALOG" && input.argument(b"INPUT").is_some();
                    if font_info
                        || dialog_input
                        || draws && command.name == b"CGINFO" && input.argument(b"COLOR").is_some()
                        || state.live.is_some()
                            && (command.name == b"WINDOWINFO"
                                || command.name == b"DIALOG"
                                || command.name == b"CGINFO"
                                    && (input.argument(b"ONMOUSE").is_some()
                                        || input.argument(b"ONMOUSE2").is_some()))
                    {
                        let query = layer::visual(self, &state, &input).map_err(at)?;
                        let answer = host
                            .visual_query(site, query)
                            .map_err(|e| at(Fault::Host(e)))?;
                        if let VisualResult::DialogInput { result, text } = answer {
                            if input.argument(b"LET").is_some() {
                                input
                                    .let_value(self, &mut state, Value::Integer(result))
                                    .map_err(at)?;
                            }
                            if input.argument(b"LETSTR").is_some() {
                                let place = input.place(self, &state, b"LETSTR").map_err(at)?;
                                self.store(
                                    &mut state,
                                    input.id,
                                    &place,
                                    Value::String(Bytes::owned(text).map_err(at)?),
                                )
                                .map_err(at)?;
                            }
                            continue;
                        }
                        let value = match answer {
                            VisualResult::Unchanged => continue,
                            VisualResult::Closed => return Ok(Stop::Closed),
                            VisualResult::Integer(value) => Value::Integer(value),
                            VisualResult::Text(bytes) => {
                                Value::String(Bytes::owned(bytes).map_err(at)?)
                            }
                            VisualResult::DialogInput { .. } => unreachable!(),
                        };
                        if let Some(output) = input.argument(b"LET") {
                            if font_info
                                && !match &value {
                                    Value::Integer(_) => matches!(output.value_type, 1 | 2),
                                    Value::String(_) => output.value_type == 3,
                                    _ => false,
                                }
                            {
                                return Err(at(Fault::Invalid("FONTINFO LET type")));
                            }
                            input.let_value(self, &mut state, value).map_err(at)?;
                        }
                        continue;
                    }
                    let mut timer_settings = [None; 4];
                    if command.name == b"SYSTEM" && matches!(version, 481 | 500 | 555) {
                        for (value, name) in timer_settings.iter_mut().zip([
                            b"TIMECOUNT".as_slice(),
                            b"TIMECOUNT2",
                            b"TIMECOUNT3",
                            b"TIMECOUNT4",
                        ]) {
                            if input.argument(name).is_some() {
                                *value = Some(input.int(self, &state, name, 0).map_err(at)?);
                            }
                        }
                    }
                    let mut visual_only = false;
                    let live_command = state.live.is_some()
                        && matches!(
                            command.name,
                            b"WINDOWEND" | b"SYSTEM" | b"INPUT" | b"MOUSE" | b"FPS"
                        );
                    let set_font = command.name == b"FONT";
                    if set_font
                        || command.name == b"CGACT"
                        || live_command
                        || draws && matches!(command.name, b"CG" | b"CGACT" | b"CGEND" | b"WINDOW")
                        || matches!(command.name, b"WINDOW" | b"SYSTEM")
                            && [b"SX".as_slice(), b"SY"]
                                .into_iter()
                                .any(|name| input.argument(name).is_some())
                    {
                        let visual = layer::visual(self, &state, &input).map_err(at)?;
                        if command.name == b"CGACT"
                            && !draws
                            && input.argument(b"ID").is_some()
                            && !layer::act_target_exists(self, &state, &input, host).map_err(at)?
                        {
                            continue;
                        }
                        host.visual(site, visual).map_err(|e| at(Fault::Host(e)))?;
                        if set_font
                            || state.live.is_some() && (live_command || command.name == b"WINDOW")
                        {
                            visual_only = true;
                        }
                    }
                    if command.name == b"SYSTEM" {
                        let timer_now = state
                            .live
                            .as_ref()
                            .map_or(state.clock_ms, |live| live.time.elapsed_ms);
                        state.clocks.set(timer_settings, timer_now);
                    }
                    if visual_only {
                        continue;
                    }
                    if matches!(command.name, b"CG" | b"CGACT" | b"CGEND" | b"CGINFO")
                        && layer::graphics(self, &mut state, &input, host).map_err(at)?
                    {
                        continue;
                    }
                    if command.name == b"PRODUCT"
                        && version == 290
                        && input.argument(b"LET").is_some()
                        && input.int(self, &state, b"COM", -1).map_err(at)? == 1
                        && let Some(code) = host
                            .product_code()
                            .map_err(|error| at(Fault::Host(error)))?
                    {
                        input
                            .let_value(self, &mut state, Value::Integer(code))
                            .map_err(at)?;
                        continue;
                    }
                    // 555 0x459ace and 0x459ac2. The titles turn it on for
                    // the credits, which run in time with the music.
                    if command.name == b"PRODUCT"
                        && version == 555
                        && let com @ (20011 | 20012) =
                            input.int(self, &state, b"COM", -1).map_err(at)?
                    {
                        state.clocks.enabled = com == 20011;
                        host.caption_pause_enabled(com == 20011);
                        continue;
                    }
                    if command.name == b"FILEACT"
                        && file_action::execute(self, &state, &input, host).map_err(at)?
                    {
                        continue;
                    }
                    if command.name == b"PRODUCT"
                        && state.layout.file_text.is_some()
                        && file_text::product(self, &mut state, &input, host).map_err(at)?
                    {
                        continue;
                    }
                    let result = match host.effect(command, script, args) {
                        Effect::Ignore => continue,
                        Effect::EmptyStringResult => Value::EMPTY,
                        Effect::IntegerResult(value) => Value::Integer(value),
                        Effect::Unsupported => {
                            return Err(at(Fault::Unsupported("command or operands")));
                        }
                    };
                    input.let_value(self, &mut state, result).map_err(at)?;
                }
            }
        }
    }

    /// The version of the script that runs first, which decides the engine's.
    pub fn version(&self) -> Option<u32> {
        let script = self.label(b"SYSTEM_START").ok()?.script_id;
        Some(self.scripts.get(&script.into())?.header.version)
    }

    fn label(&self, name: &[u8]) -> Result<&Label<'a>, Fault> {
        let mut exact = self.labels.labels.iter().filter(|label| label.name == name);
        match (exact.next(), exact.next()) {
            (Some(label), None) => return Ok(label),
            (None, None) if name.is_ascii() => {}
            _ => return Err(Fault::Label(name.escape_ascii().to_string())),
        }
        let mut folded = self
            .labels
            .labels
            .iter()
            .filter(|label| label.name.eq_ignore_ascii_case(name));
        match (folded.next(), folded.next()) {
            (Some(label), None) => Ok(label),
            _ => Err(Fault::Label(name.escape_ascii().to_string())),
        }
    }

    fn label_pc(&self, label: &Label<'_>) -> Result<Pc, Fault> {
        let script = u32::from(label.script_id);
        let instructions = self
            .scripts
            .get(&script)
            .ok_or(Fault::MissingScript(script))?;
        let index = instruction_index(instructions, script, label.instruction)?;
        Ok(Pc { script, index })
    }

    fn evaluate(
        &self,
        state: &State<'a>,
        script: u32,
        value_type: u8,
        bytes: &'a [u8],
    ) -> Result<Value<'a>, Fault> {
        let lane = value::Lane::for_type(value_type);
        self.evaluate_on(state, script, value_type, lane, bytes)
    }

    /// Evaluates with `lane` at the top level. A bare task argument keeps
    /// the projection for `value_type`; the floating LET rule is unverified
    /// for it.
    fn evaluate_on(
        &self,
        state: &State<'a>,
        script: u32,
        value_type: u8,
        lane: value::Lane,
        bytes: &'a [u8],
    ) -> Result<Value<'a>, Fault> {
        let plain = value::plain(state.rules, lane, bytes, |place| {
            if task_expression_register(state.layout, place).is_some() {
                return Err(Fault::Unsupported("compound task parameter expression"));
            }
            self.read(state, script, place)
        });
        let consumed_task = Cell::new(false);
        let read = |place: &Place| {
            if task_expression_register(state.layout, place).is_some() {
                consumed_task.set(true);
            }
            self.read(state, script, place)
        };
        let operand = match plain {
            Some(operand) => Ok(operand),
            None => value::evaluate_mode(state.precision, state.rules, lane, bytes, read),
        };
        if consumed_task.get() {
            return Err(Fault::Unsupported("compound task parameter expression"));
        }
        let operand = operand?;
        if let value::Operand::Place(place) = &operand
            && let Some((field, count)) = task_expression_register(state.layout, place)
        {
            let value = state.task_arguments.get(field, place, count)?;
            let value = if place.prefix == b'#' {
                Value::Integer(0)
            } else {
                value
            };
            return match (value_type, value) {
                (1 | 2, Value::String(_)) => {
                    Err(Fault::Unsupported("numeric task string expression"))
                }
                (1 | 2, value) => Ok(lane.convert(value)),
                (3, Value::String(value)) => Ok(Value::String(value)),
                (3, _) => Ok(Value::EMPTY),
                _ => Err(Fault::Unsupported("task parameter expression mode")),
            };
        }
        operand.pushed(state.rules, lane, read)
    }

    fn read(&self, state: &State<'a>, script: u32, place: &Place) -> Result<Value<'a>, Fault> {
        self.read_at(state, script, place, 0)
    }

    fn read_at(
        &self,
        state: &State<'a>,
        script: u32,
        place: &Place,
        depth: u8,
    ) -> Result<Value<'a>, Fault> {
        if depth == 64 {
            return Err(Fault::Invalid("variable initializer reference depth"));
        }
        let string_handle = place.prefix == b'#'
            && state.layout.file_text.is_some()
            && matches!(&place.selection, Selection::Cell(indices) if indices.as_slice() == [0]);
        if string_handle || place.prefix == b'`' {
            let offset = match &place.selection {
                Selection::Scalar => 0,
                Selection::Cell(indices) => match indices.as_slice() {
                    [index] if (0..=i64::from(u32::MAX)).contains(index) => *index,
                    _ => {
                        return Err(Fault::Unsupported(
                            "address of a multidimensional array cell",
                        ));
                    }
                },
                Selection::Array => return Err(Fault::Unsupported("address of an entire array")),
            };
            let declaration = state.variable_definition(script, place.slot)?;
            return Ok(Value::Integer(file_text::address(
                place.slot,
                offset as u32,
                declaration,
            )));
        }
        let value = self.read_value(state, script, place, depth)?;
        if place.prefix == b'#' {
            Ok(Value::String(value.string()?))
        } else {
            Ok(value)
        }
    }

    fn read_value(
        &self,
        state: &State<'a>,
        script: u32,
        place: &Place,
        depth: u8,
    ) -> Result<Value<'a>, Fault> {
        let slot = place.slot;
        if slot >= FIRST_VARIABLE {
            if !matches!(place.prefix, b'@' | b'$' | b'#' | b'`') {
                return Err(Fault::Unsupported("variable reference"));
            }
            return self.read_variable(state, script, place, depth);
        }
        if let Some(value) = state
            .calendar
            .as_ref()
            .and_then(|calendar| calendar.read(place))
        {
            return Ok(Value::Integer(value));
        }
        if let Some(value) = state.paths.as_ref().and_then(|paths| paths.read(place)) {
            return value;
        }
        if place.prefix == b'$'
            && place.selection == Selection::Scalar
            && let Some(menus) = &state.menus
            && slot == menus.layout.namespace
        {
            return Ok(Value::String(menus.namespace.clone()));
        }
        if place.prefix == b'@'
            && place.selection == Selection::Scalar
            && let Some(menus) = &state.menus
            && slot == menus.layout.command
        {
            return Ok(Value::Integer(menus.command.get()));
        }
        if place.prefix == b'$'
            && place.selection == Selection::Scalar
            && slot == state.sound.directory_slot()
        {
            return Ok(Value::String(Bytes::Borrowed(state.sound.directory())));
        }
        if let Some(base) = state.layout.word_text
            && place.prefix == b'$'
            && place.selection == Selection::Scalar
            && matches!(slot.checked_sub(base), Some(0 | 1))
        {
            return state.word_buffer.read(slot != base).map(Value::String);
        }
        if let Some(text_slot) = state.layout.file_text
            && ((slot == text_slot && place.prefix == b'$')
                || (matches!(slot.checked_sub(text_slot - 2), Some(0 | 1)) && place.prefix == b'@'))
            && let Selection::Cell(indices) = &place.selection
            && let [handle, index] = indices.as_slice()
        {
            let (slot, offset, declaration) = file_text::address_parts(*handle);
            let index = offset
                .checked_add(*index)
                .ok_or(Fault::Invalid("variable handle index"))?;
            if place.prefix == b'$'
                && let Some(row) = state.text_files.row(slot, index)
            {
                return Ok(row);
            }
            let place = Place {
                slot,
                prefix: place.prefix,
                selection: Selection::Cell([index].into()),
            };
            if let Some(declaration) = declaration {
                if !state.declarations.is_at_slot(declaration, slot) {
                    return Err(Fault::Invalid("variable handle declaration"));
                }
                return self.read_shared(state, declaration, &place, depth);
            }
            if slot < 128 {
                return Err(Fault::Invalid("variable handle"));
            }
            return self.read_value(state, script, &place, depth);
        }
        if place.prefix == b'@'
            && let Some(value) = state
                .live
                .as_ref()
                .and_then(|live| live.read(slot, &place.selection))
        {
            return Ok(Value::Integer(value));
        }
        if state.live.is_none()
            && place.prefix == b'@'
            && slot == state.layout.key_table()
            && let Selection::Cell(index) = &place.selection
        {
            // Cells are Win32 virtual keys, and 1 is the left button.
            return Ok(Value::Integer(match index.as_slice() {
                [1] => state.key_count(state.layout.left_button),
                [2..=255] => state.key_count(slot),
                _ => 0,
            }));
        }
        if place.selection == Selection::Scalar && place.prefix == b'@' {
            if slot == 10 {
                return Ok(Value::Float(std::f64::consts::PI));
            }
            if state.layout.is_key(slot) {
                return Ok(Value::Integer(state.key_count(slot)));
            }
            if Some(slot) == state.layout.game_clock {
                return Ok(Value::Integer(state.timer(0)));
            }
            if Some(slot) == state.layout.texture_backend {
                return Ok(Value::Integer(i64::from(state.texture_backend)));
            }
            // The engine fills this slot from GetDeviceCaps(BITSPIXEL).
            if Some(slot) == state.layout.color_depth {
                return Ok(Value::Integer(32));
            }
            if slot == 4 {
                return Ok(Value::Integer(i64::from(state.sound.enabled())));
            }
        }
        if !matches!(place.prefix, b'@' | b'$' | b'#' | b'`') {
            return Err(Fault::Unsupported("variable reference"));
        }
        if slot == 1
            && place.prefix == b'@'
            && let Selection::Cell(indices) = &place.selection
            && let [index @ 0..=4] = indices.as_slice()
        {
            let time = if *index == 0 {
                i64::from(
                    state
                        .live
                        .as_ref()
                        .map_or(state.clock_ms, |live| live.time.system_ms)
                        as u32,
                )
            } else {
                state.timer(*index as usize - 1)
            };
            return Ok(Value::Integer(time));
        }
        if slot == state.layout.characters && place.prefix == b'$' {
            return storage::character(place);
        }
        if slot == state.layout.loop_counter && place.selection == Selection::Scalar {
            return Ok(Value::Integer(state.frame.blocks.loop_counter()));
        }
        if let Some((register, field, count)) = register(state.layout, place) {
            return state.registers(register).get(field, place, count);
        }
        self.read_variable(state, script, place, depth)
    }

    /// Reads a slot that is no register or system variable.
    fn read_variable(
        &self,
        state: &State<'a>,
        script: u32,
        place: &Place,
        depth: u8,
    ) -> Result<Value<'a>, Fault> {
        let slot = place.slot;
        if let Some(variable) = state.runtime_variable(slot)? {
            return variable.read(place);
        }
        if let Some(value) = state.frame.locals.get(&(script, slot)) {
            return value.read(place);
        }
        let Some(index) = state.declarations.find(script, slot)? else {
            if place.selection == Selection::Scalar {
                if !self.scripts.contains_key(&script) {
                    return Err(Fault::MissingScript(script));
                }
                return state
                    .local_defaults
                    .get(&(script, slot))
                    .cloned()
                    .ok_or(Fault::Variable(slot));
            }
            return Err(Fault::Variable(slot));
        };
        self.read_shared(state, index, place, depth)
    }

    fn read_shared(
        &self,
        state: &State<'a>,
        index: usize,
        place: &Place,
        depth: u8,
    ) -> Result<Value<'a>, Fault> {
        if let Some(variable) = state.runtime_variable(place.slot)? {
            return variable.read(place);
        }
        if let Some(value) = state.shared.get(&index) {
            return value.read(place);
        }
        storage::cell(state.declarations.dimensions(index), place)?;
        state
            .declarations
            .initial(index, state.precision, state.rules, |source, place| {
                self.read_at(state, source, place, depth + 1)
            })
    }

    /// A destination evaluates on the integer stack to a variable place.
    fn destination(&self, state: &State<'a>, script: u32, bytes: &'a [u8]) -> Result<Place, Fault> {
        let read = |place: &Place| self.read(state, script, place);
        match value::plain(state.rules, value::Lane::Integer, bytes, read) {
            Some(operand) => operand,
            None => value::evaluate(state.precision, state.rules, bytes, read)?,
        }
        .place()
    }

    fn assign(
        &self,
        state: &mut State<'a>,
        script: u32,
        place: Place,
        value: Value<'a>,
        command: &[u8],
        assignment: u8,
    ) -> Result<(), Fault> {
        let slot = place.slot;
        if command == b"LET"
            && place.prefix == b'@'
            && place.selection == Selection::Scalar
            && slot == 4
        {
            return Err(Fault::Invalid("read-only sound device"));
        }
        if command == b"LET"
            && place.prefix == b'$'
            && place.selection == Selection::Scalar
            && slot == state.sound.directory_slot()
        {
            return Err(Fault::Invalid("read-only sound directory"));
        }
        let location = (script, slot);
        if command != b"LET" {
            let default = match command {
                b"INT" => Value::Integer(value.int_at(state.rules)?),
                b"FLT" => Value::Float(value.float()?),
                b"STR" => Value::String(value.string()?),
                _ => value,
            };
            let var = Variable::new(&storage::dimensions(&place)?, default)?;
            if let Some(variables) = &mut state.runtime_variables {
                variables.slots.try_reserve(1).map_err(Fault::Allocation)?;
                variables
                    .slots
                    .entry(slot)
                    .or_insert(storage::RuntimeVariable {
                        definition: None,
                        data: None,
                    })
                    .data = Some(var);
            } else {
                state
                    .frame
                    .locals
                    .try_reserve(1)
                    .map_err(Fault::Allocation)?;
                state.frame.locals.insert(location, var);
            }
            return Ok(());
        }
        if place.prefix == b'@'
            && place.selection == Selection::Scalar
            && let Some(menus) = &state.menus
            && slot == menus.layout.command
        {
            // The native kernel setter copies the evaluated RHS. It does not
            // apply the compound operator used for ordinary variables.
            menus.command.set(value.int_at(state.rules)?);
            return Ok(());
        }
        let value = match assignment {
            0 => value,
            1..=8 => {
                let op = ["+", "-", "*", "/", "%", "&", "|", "^"][usize::from(assignment) - 1];
                value::compound(
                    state.precision,
                    state.rules,
                    op,
                    self.read(state, script, &place)?,
                    value,
                )?
            }
            _ => return Err(Fault::Unsupported("assignment operator")),
        };
        if state.live.is_none()
            && state.layout.is_key(slot)
            && place.prefix == b'@'
            && place.selection == Selection::Scalar
        {
            let value = value.int_at(state.rules)?;
            // Only the click the host made holds a button down.
            let value = match state.keys.get(&slot) {
                Some(&(clock, held)) if clock == state.clock_ms && held > 0 => value.max(0),
                _ => value.min(0),
            };
            state.keys.insert(slot, (state.clock_ms, value));
            return Ok(());
        }
        if place.prefix == b'$'
            && place.selection == Selection::Scalar
            && let Some(menus) = &mut state.menus
            && slot == menus.layout.namespace
        {
            if assignment != 0 {
                return Err(Fault::Unsupported("compound menu namespace assignment"));
            }
            return menus.set_namespace(value.string()?);
        }
        self.store(state, script, &place, value)
    }

    /// Writes one value to the place a read of the same reference would
    /// see: a call or task register cell, or variable storage.
    fn store(
        &self,
        state: &mut State<'a>,
        script: u32,
        place: &Place,
        value: impl Into<WriteValue<'a>>,
    ) -> Result<(), Fault> {
        let value = value.into();
        let rules = state.rules;
        if place.slot >= FIRST_VARIABLE {
            return self
                .variable_mut(state, script, place.slot)?
                .write_at(rules, place, value);
        }
        if place.slot == 10 && place.prefix == b'@' && place.selection == Selection::Scalar {
            return Ok(());
        }
        if place.prefix == b'@'
            && let Some(live) = &mut state.live
            && live.write_integer(place.slot, &place.selection, || value.int_at(rules))?
        {
            return Ok(());
        }
        if let Some((register, field, count)) = register(state.layout, place) {
            return state
                .registers_mut(register)
                .set(field, place, count, rules, value);
        }
        self.variable_mut(state, script, place.slot)?
            .write_at(rules, place, value)
    }

    fn variable_mut<'state>(
        &self,
        state: &'state mut State<'a>,
        script: u32,
        slot: u16,
    ) -> Result<&'state mut Variable<'a>, Fault> {
        let layout = state.layout;
        if [layout.parameters, layout.returns]
            .into_iter()
            .any(|base| slot.checked_sub(base).is_some_and(|offset| offset < 4))
        {
            return Err(Fault::Unsupported(
                "whole-variable operation on a call register",
            ));
        }
        if state
            .runtime_variables
            .as_ref()
            .is_some_and(|variables| variables.slots.contains_key(&slot))
        {
            return state
                .runtime_variables
                .as_mut()
                .and_then(|variables| variables.slots.get_mut(&slot))
                .and_then(|variable| variable.data.as_mut())
                .ok_or(Fault::Unsupported("untyped variable initializer"));
        }
        let location = (script, slot);
        if state.frame.locals.contains_key(&location) {
            return state
                .frame
                .locals
                .get_mut(&location)
                .ok_or(Fault::Variable(slot));
        }
        let index = state
            .declarations
            .find(script, slot)?
            .ok_or(Fault::Variable(slot))?;
        if !state.shared.contains_key(&index) {
            let var = Variable::new(
                state.declarations.dimensions(index),
                state.declarations.initial(
                    index,
                    state.precision,
                    state.rules,
                    |source, place| self.read_at(state, source, place, 1),
                )?,
            )?;
            state.shared.try_reserve(1).map_err(Fault::Allocation)?;
            state.shared.insert(index, var);
        }
        state.shared.get_mut(&index).ok_or(Fault::Variable(slot))
    }

    fn activate_variables(&self, state: &mut State<'a>, script: Option<u32>) -> Result<(), Fault> {
        let Some(variables) = &mut state.runtime_variables else {
            return Ok(());
        };
        if let Some(script) = script {
            if variables.cached_scripts.contains(&script) {
                return Ok(());
            }
            variables
                .cached_scripts
                .try_reserve(1)
                .map_err(Fault::Allocation)?;
            variables.cached_scripts.insert(script);
        }
        for (index, variable) in state.declarations.rows().iter().enumerate() {
            use crate::ybn::VariableScope;
            let applies = match (script, variable.scope) {
                (None, VariableScope::Global | VariableScope::Folder) => true,
                (Some(script), VariableScope::Static) => script == u32::from(variable.script_id),
                _ => false,
            };
            if !applies {
                continue;
            }
            self.initialize_variable(state, index)?;
        }
        Ok(())
    }

    fn initialize_variable(&self, state: &mut State<'a>, index: usize) -> Result<(), Fault> {
        let variable = &state.declarations.rows()[index];
        let data = if matches!(variable.initial, crate::ybn::VariableInitial::Unused) {
            None
        } else {
            Some(Variable::new(
                &variable.dimensions,
                state.declarations.initial(
                    index,
                    state.precision,
                    state.rules,
                    |source, place| self.read_at(state, source, place, 1),
                )?,
            )?)
        };
        let variables = state
            .runtime_variables
            .as_mut()
            .ok_or(Fault::Invalid("variable storage"))?;
        variables.slots.try_reserve(1).map_err(Fault::Allocation)?;
        variables.slots.insert(
            variable.slot,
            storage::RuntimeVariable {
                definition: Some(index),
                data,
            },
        );
        Ok(())
    }

    /// Every engine applies Z, then the label, E and A, SCRIPTPOS and RESTART
    /// to one task. An operand the command leaves out keeps the old value.
    fn task(
        &self,
        state: &mut State<'a>,
        mut pc: Pc,
        input: &Operands<'a, '_>,
        host: &mut impl Host,
    ) -> Result<Option<Pc>, Fault> {
        let version = input.script.header.version;
        let id = self.task_id(state, input)?;
        let destination = match input.argument(b"#") {
            Some(_) => {
                let label = input.value(self, state, b"#")?.string()?;
                Some(self.label_pc(state.label(label.get())?)?)
            }
            None => None,
        };
        // The engine stores the low byte.
        let mut switches = [None; 2];
        for (name, switch) in [b"E", b"A"].into_iter().zip(&mut switches) {
            if input.argument(name).is_some() {
                *switch = Some(input.int(self, state, name, 1)? as u8 != 0);
            }
        }
        // Every engine restarts by presence, including RESTART=0. The operand
        // is still evaluated.
        input.int(self, state, b"RESTART", 0)?;
        let restart = input.argument(b"RESTART").is_some();
        let saved = match input.argument(b"SCRIPTPOS") {
            Some(_) => input.value(self, state, b"SCRIPTPOS")?.string()?,
            None => Bytes::Borrowed(b""),
        };
        let saved = (!saved.get().is_empty())
            .then(|| self.restore_task(version, saved.get()))
            .transpose()?;
        let priority = match input.argument(b"Z") {
            Some(arg) => {
                let bytes = destination_bytes(input.script, arg)?;
                let value = self
                    .evaluate(state, input.id, arg.value_type, bytes)?
                    .int_at(state.rules)?;
                Some((arg.assignment, value))
            }
            None => None,
        };
        let mut arguments = Parameters::default();
        for arg in input.args.iter().filter(|_| destination.is_some()) {
            let name = input
                .command
                .arguments
                .get(usize::from(arg.id))
                .ok_or(Fault::Invalid("TASK operand ID"))?
                .name;
            if [b"TINT".as_slice(), b"TFLT", b"TSTR"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
            {
                let value = self.evaluate(
                    state,
                    input.id,
                    arg.value_type,
                    expression_bytes(input.script, arg)?,
                )?;
                arguments.put(name, b"T", state.layout, state.rules, value)?;
            }
        }
        if let Some(destination) = destination {
            self.activate_variables(state, Some(destination.script))?;
        }
        if let Some(saved) = &saved {
            self.activate_variables(state, Some(saved.pc.script))?;
        }

        let own = state.current.name.get().eq_ignore_ascii_case(id.get());
        let exists = own || state.scheduler.get(id.get()).is_some();
        let created = destination.is_some() && !exists;
        match destination {
            Some(_) if exists && matches!(version, 247 | 290) => {
                return Err(Fault::Invalid("task already exists"));
            }
            Some(destination) if !exists => {
                let mut task = Task::new(native::copy(id.get())?);
                // The list position follows Z, so a new task needs it first.
                if let Some((assignment, value)) = priority
                    && (version != 555 || !restart)
                {
                    task.assign_priority(assignment, value);
                }
                let wake = state.now();
                let context = Context::fresh(task, destination, Parameters::default(), wake);
                state.scheduler.create(context)?;
            }
            _ => {}
        }
        let (task, next, frame, callers, registers) = if own {
            (
                &mut state.current,
                &mut pc,
                &mut state.frame,
                &mut state.callers,
                &mut state.task_arguments,
            )
        } else {
            let context = state.scheduler.get_mut(id.get());
            let context = context.ok_or(Fault::Invalid("task does not exist"))?;
            (
                &mut context.task,
                &mut context.pc,
                &mut context.frame,
                &mut context.callers,
                &mut context.arguments,
            )
        };
        let old_priority = task.priority;
        let mut assigned = false;
        if let Some((assignment, value)) = priority {
            if version != 555 {
                assigned = !created || restart;
                if !created {
                    task.assign_priority(assignment, value);
                }
                // RESTART applies the operand a second time.
                if restart {
                    task.assign_priority(assignment, value);
                }
            } else if !restart && !created {
                // With RESTART, 555 takes Z as where the pass starts over.
                task.assign_priority(assignment, value);
                assigned = true;
            }
        }
        if let Some(destination) = destination {
            *next = destination;
            *registers = arguments;
        }
        let [enabled, active] = switches;
        task.enabled = enabled.unwrap_or(task.enabled);
        task.active = active.unwrap_or(task.active);
        if let Some(saved) = saved {
            *next = saved.apply(task, frame, callers);
        }
        if assigned {
            state.place_task(id.get(), old_priority);
        }
        if restart {
            let cutoff = if version == 555 {
                priority.map(|(_, value)| value)
            } else {
                None
            };
            state.scheduler.request_restart(cutoff);
        }
        if !state.current.enabled || !state.current.active {
            return state.switch(pc, Some(state.now()), host);
        }
        Ok(Some(pc))
    }

    /// The task a command names. 247 and 290 append NO to the ID.
    fn task_id(&self, state: &State<'a>, input: &Operands<'a, '_>) -> Result<Bytes<'a>, Fault> {
        let name = match input.argument(b"ID") {
            Some(_) => input.value(self, state, b"ID")?.string()?,
            None if input.argument(b"NO").is_some() => Bytes::Borrowed(b"".as_slice()),
            None => state.current.name.clone(),
        };
        if input.argument(b"NO").is_none() {
            return Ok(name);
        }
        let number = input.int(self, state, b"NO", 0)?;
        name.join(&Bytes::owned(format!(".{number}").into_bytes())?)
    }

    fn task_info(
        &self,
        state: &mut State<'a>,
        pc: Pc,
        input: &Operands<'a, '_>,
    ) -> Result<(), Fault> {
        let mut field = [
            b"EXIST".as_slice(),
            b"E",
            b"A",
            b"Z",
            b"FILE",
            b"FILE0",
            b"LINE",
            b"LINE0",
            b"TEXTLINE",
            b"NEXTVOICE",
            b"IFNEST",
            b"GOSUBNEST",
            b"LOOPNEST",
            b"FILENO",
            b"FILENO0",
            b"SCRIPTPOS",
        ]
        .into_iter()
        .find(|name| input.argument(name).is_some());
        // FILENO0 falls through to SCRIPTPOS in the 481/555 handler.
        if field == Some(b"FILENO0")
            && input.argument(b"SCRIPTPOS").is_some()
            && input
                .argument(b"LET")
                .is_some_and(|arg| arg.value_type == 3)
        {
            field = Some(b"SCRIPTPOS");
        }
        let id = self.task_id(state, input)?;
        let own = id.get().eq_ignore_ascii_case(state.current.name.get());
        let other = state.scheduler.get(id.get());
        let task = if own {
            Some(&state.current)
        } else if let Some(other) = other {
            Some(&other.task)
        } else {
            // Every query about a missing task empties the destination.
            let text = input
                .argument(b"LET")
                .is_some_and(|arg| arg.value_type == 3);
            let empty = if text {
                Value::EMPTY
            } else {
                Value::Integer(0)
            };
            return input.let_value(self, state, empty);
        };
        let Some(field) = field else {
            return Ok(());
        };
        if matches!(field, b"FILE" | b"FILE0" | b"SCRIPTPOS")
            && input.argument(b"LET").is_none_or(|arg| arg.value_type != 3)
        {
            return Ok(());
        }
        let asks = |name: &[u8]| field == name;
        let nest = || {
            let (frame, callers) = match other {
                Some(other) if !own => (&other.frame, &other.callers),
                _ => (&state.frame, &state.callers),
            };
            let depths = callers.iter().chain([frame]).map(|f| f.blocks.depths());
            let (conditions, loops) = depths.fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
            (conditions, callers.len(), loops)
        };
        // FILE0/FILENO0/LINE0 (481 and 555) read the caller of the outermost
        // GOSUB that has not returned, or the current position without one.
        // Positions are the instruction last fetched: `pc` and saved return
        // addresses point one past it.
        let outermost = matches!(field, b"FILE0" | b"FILENO0" | b"LINE0");
        let pos = if own {
            let caller = outermost
                .then(|| outermost_caller(&state.frame, &state.callers))
                .flatten();
            Some(fetched(caller.unwrap_or(pc)))
        } else {
            other.map(|t| {
                let caller = outermost
                    .then(|| outermost_caller(&t.frame, &t.callers))
                    .flatten();
                fetched(caller.unwrap_or(t.pc))
            })
        };
        let value = if asks(b"SCRIPTPOS") {
            Value::String(if own {
                self.save_task(pc, &state.current, &state.frame, &state.callers)?
            } else if let Some(other) = other {
                self.save_task(other.pc, &other.task, &other.frame, &other.callers)?
            } else {
                Bytes::Borrowed(b"")
            })
        } else if asks(b"EXIST") {
            Value::Integer(i64::from(task.is_some()))
        } else if asks(b"E") {
            Value::Integer(i64::from(task.is_some_and(|t| t.enabled)))
        } else if asks(b"A") {
            Value::Integer(i64::from(task.is_some_and(|t| t.active)))
        } else if asks(b"Z") {
            Value::Integer(task.map_or(0, |t| t.priority))
        } else if asks(b"TEXTLINE") {
            Value::Integer(task.map_or(0, |t| i64::from(t.text_line as i32)))
        } else if asks(b"NEXTVOICE") {
            Value::Integer(task.map_or(0, |t| i64::from(t.next_voice as i32)))
        } else if asks(b"IFNEST") {
            Value::Integer(nest().0 as i64)
        } else if asks(b"GOSUBNEST") {
            Value::Integer(nest().1 as i64)
        } else if asks(b"LOOPNEST") {
            Value::Integer(nest().2 as i64)
        } else if asks(b"FILENO") || asks(b"FILENO0") {
            Value::Integer(pos.map_or(0, |p| i64::from(p.script)))
        } else if asks(b"LINE") || asks(b"LINE0") {
            // 247 (0x429221) and 290 (0x438ad9) read the task's last line. The
            // others look up its position (481 0x453d7c, 500, 555 likewise).
            Value::Integer(if matches!(input.script.header.version, 247 | 290) {
                task.map_or(0, |task| i64::from(task.source_line as i32))
            } else {
                pos.and_then(|p| self.scripts.get(&p.script)?.instructions().get(p.index))
                    .map_or(0, |i| i64::from(i.line as i32))
            })
        } else if asks(b"FILE") || asks(b"FILE0") {
            Value::String(Bytes::Borrowed(
                pos.and_then(|p| self.script_index?.scripts.iter().find(|e| e.id == p.script))
                    .map_or(b"".as_slice(), |e| e.source_path),
            ))
        } else {
            return Err(Fault::Unsupported("TASKINFO query"));
        };
        input.let_value(self, state, value)
    }

    fn call_parameters(
        &self,
        state: &State<'a>,
        script: &'a Script,
        script_id: u32,
        command: &Command<'_>,
        args: &[Argument],
        result: bool,
    ) -> Result<Parameters<'a>, Fault> {
        let mut values = Parameters::default();
        for arg in args {
            let name = command
                .arguments
                .get(usize::from(arg.id))
                .ok_or(Fault::Invalid("call operand ID"))?
                .name;
            if name == b"#" && !result {
                continue;
            }
            let value = self.evaluate(
                state,
                script_id,
                arg.value_type,
                expression_bytes(script, arg)?,
            )?;
            values.put(
                name,
                if result { b"R" } else { b"P" },
                state.layout,
                state.rules,
                value,
            )?;
        }
        Ok(values)
    }
}

impl<'a> State<'a> {
    fn emit_word(&mut self, host: &mut impl Host, site: Site, text: &[u8]) -> Result<(), Fault> {
        host.word(site, text).map_err(Fault::Host)?;
        if self.live.is_none() && host.stop_at_click() {
            self.scheduler.capture_text(self.current.name.clone());
        }
        Ok(())
    }

    /// Move a task to where its new Z puts it.
    fn place_task(&mut self, id: &[u8], old: i64) {
        if self.current.name.get().eq_ignore_ascii_case(id) {
            self.current.rank = self.scheduler.assigned_rank(old, &self.current);
        } else if let Some(context) = self.scheduler.get(id) {
            let task = context.task.clone();
            let rank = self.scheduler.assigned_rank(old, &task);
            if let Some(context) = self.scheduler.get_mut(id) {
                context.task.rank = rank;
            }
            self.scheduler.sort();
        }
    }

    fn stop_after_scene(&mut self, pc: Pc, host: &mut impl Host) -> Result<Option<Pc>, Fault> {
        self.text_stop = Some(Stop::ClickWait);
        self.switch(pc, None, host)
    }

    fn advance_native_text(&mut self, host: &mut impl Host) -> Result<(), Fault> {
        let only_text = self.live.is_none() && self.scheduler.only_text_waits();
        let clicked = self.live.as_ref().is_some_and(|live| {
            self.native_text.button_slots().0.into_iter().any(|key| {
                live.read(
                    self.layout.key_table(),
                    &Selection::Cell([i64::from(key)].into()),
                ) == Some(1)
            })
        });
        let skip = self.live.as_ref().is_some_and(|live| {
            self.native_text.button_slots().1.into_iter().any(|key| {
                live.read(
                    self.layout.key_table(),
                    &Selection::Cell([i64::from(key)].into()),
                )
                .is_some_and(|held| held > 0)
            })
        });
        let step = host
            .native_text_frame(self.clock_ms, clicked, skip)
            .map_err(Fault::Host)?;
        if step == 2 && host.stop_at_click() {
            self.text_stop = Some(Stop::ClickWait);
        }
        if step == 0 {
            self.scheduler.release_text(self.clock_ms);
        }
        if step == 3 && only_text {
            host.text_stuck().map_err(Fault::Host)?;
        }
        Ok(())
    }

    fn label(&self, name: &[u8]) -> Result<&'a Label<'a>, Fault> {
        let found = self.labels.get(name).copied().or_else(|| {
            if name.is_ascii() {
                self.folded_labels.get(&name.to_ascii_uppercase()).copied()
            } else {
                None
            }
        });
        found
            .flatten()
            .ok_or_else(|| Fault::Label(name.escape_ascii().to_string()))
    }

    fn call(&mut self, pc: Pc, destination: Pc, parameters: Parameters<'a>) -> Result<(), Fault> {
        if self.callers.len() == CALL_LIMIT {
            return Err(Fault::CallLimit);
        }
        self.callers.try_reserve(1).map_err(Fault::Allocation)?;
        let callee = Frame {
            entry: Some(destination),
            return_to: Some(pc),
            parameters,
            ..Frame::default()
        };
        self.callers
            .push(std::mem::replace(&mut self.frame, callee));
        Ok(())
    }

    fn stop(&self) -> Stop {
        if let Some(stop) = self.text_stop {
            stop
        } else if self.live.as_ref().is_some_and(|live| live.closed) {
            Stop::Closed
        } else {
            Stop::End
        }
    }

    fn now(&self) -> Wake {
        self.live.as_ref().map_or(
            Wake {
                millis: self.clock_ms,
                frames: 0,
            },
            |live| Wake {
                millis: live.time.elapsed_ms,
                frames: 0,
            },
        )
    }

    fn frame_wait(&self, frames: u64) -> Wake {
        let mut wake = Wake {
            frames,
            ..self.now()
        };
        if self.live.is_none() {
            wake.millis = wake.millis.saturating_add(FRAME_MS);
        }
        wake
    }

    fn live_wait(&self, frames: i64, millis: i64) -> Result<Option<Wake>, Fault> {
        if frames < 0 || millis < 0 {
            return Err(Fault::Invalid("negative WAIT operand"));
        }
        if frames > 0 {
            return Ok(Some(self.frame_wait(frames as u64)));
        }
        Ok((millis > 0).then(|| Wake {
            millis: self.now().millis.saturating_add(millis),
            ..self.frame_wait(1)
        }))
    }

    fn switch(
        &mut self,
        pc: Pc,
        wake: Option<Wake>,
        host: &mut impl Host,
    ) -> Result<Option<Pc>, Fault> {
        if let Some(wake) = wake {
            self.scheduler.start(Context {
                task: self.current.clone(),
                pc,
                frame: std::mem::take(&mut self.frame),
                callers: std::mem::take(&mut self.callers),
                arguments: std::mem::take(&mut self.task_arguments),
                wake,
                visited: self.task_visited,
            })?;
        }
        let next = loop {
            if self.text_stop.is_none()
                && self.live.is_none()
                && self.scheduler.text_wait_due(self.clock_ms)
            {
                self.advance_native_text(host)?;
            }
            if self.text_stop.is_some()
                && (self.live.is_some() || !self.scheduler.has_ready_at(self.clock_ms))
            {
                return Ok(None);
            }
            if self.live.is_none() && self.scheduler.replay_restart(self.clock_ms, FRAME_MS) {
                continue;
            }
            if self.text_stop.is_none()
                && self.live.is_none()
                && let Some(visit) = self.scheduler.text_visit(self.clock_ms, FRAME_MS)
            {
                if host.headless_frame(self.clock_ms).map_err(Fault::Host)? {
                    self.text_stop = Some(Stop::Frame);
                    return Ok(None);
                }
                self.clock_ms = visit;
                self.presented_at = visit;
                // A text stop follows without another instruction.
                sound::advance(self, host)?;
                self.movie.advance(host, self.clock_ms)?;
                continue;
            }
            if self.live.is_none() {
                match self.scheduler.next() {
                    Some(next) => break next,
                    None => return Ok(None),
                }
            }
            match self.scheduler.visit(self.now().millis) {
                Visit::Run(next) => break *next,
                Visit::Text => {
                    self.advance_native_text(host)?;
                    continue;
                }
                Visit::Done if self.scheduler.restart_pass() => continue,
                Visit::Done => {}
            }
            let Some(live) = &mut self.live else {
                return Ok(None);
            };
            if !self.scheduler.has_active() {
                return Ok(None);
            }
            let Some(mut input) = host.next_frame().map_err(Fault::Host)? else {
                live.closed = true;
                return Ok(None);
            };
            input.time = self.clocks.sample(input.time, host.caption_pause_ms());
            self.clock_ms = input.time.game_ms;
            live.advance(input);
            self.scheduler.input_pass();
            sound::advance(self, host)?;
            self.movie.advance(host, self.clock_ms)?;
        };
        if self.live.is_none() {
            self.clock_ms = self.clock_ms.max(next.wake.millis);
        }
        if self.text_stop.is_none() && self.pending_click.is_some_and(|wake| self.clock_ms >= wake)
        {
            self.pending_click = None;
            self.press_left_button();
        }
        self.word_buffer.resume(next.task.name.get());
        self.current = next.task;
        self.task_visited = next.visited;
        self.frame = next.frame;
        self.callers = next.callers;
        self.task_arguments = next.arguments;
        Ok(Some(next.pc))
    }
}

fn instruction_index(script: &Script, id: u32, address: u32) -> Result<usize, Fault> {
    script
        .index_at_address(address)
        .ok_or(Fault::Address(id, address))
}

fn named_argument<'a>(
    command: &Command<'_>,
    args: &'a [Argument],
    name: &[u8],
) -> Option<&'a Argument> {
    let mut matching = args.iter().filter(|arg| {
        command
            .arguments
            .get(usize::from(arg.id))
            .is_some_and(|definition| definition.name == name)
    });
    match (matching.next(), matching.next()) {
        (Some(arg), None) => Some(arg),
        _ => None,
    }
}

fn expression_bytes<'a>(script: &'a Script, arg: &Argument) -> Result<&'a [u8], Fault> {
    if arg.assignment != 0 {
        return Err(Fault::Unsupported("expression argument assignment"));
    }
    destination_bytes(script, arg)
}

fn destination_bytes<'a>(script: &'a Script, arg: &Argument) -> Result<&'a [u8], Fault> {
    // 481, 500 and 555 add type 4, a string expression evaluated on the
    // floating stack. The older entry tables end at type 3.
    let last_type = if matches!(script.header.version, 481 | 500 | 555) {
        4
    } else {
        3
    };
    if arg.kind != ArgumentKind::Expression || arg.value_type > last_type {
        return Err(Fault::Unsupported("expression argument type"));
    }
    script
        .argument_bytes(arg)
        .ok_or(Fault::Invalid("expression payload"))
}

fn scalar_defaults(
    scripts: &HashMap<u32, Script>,
    commands: &Commands<'_>,
) -> Result<HashMap<(u32, u16), Value<'static>>, Fault> {
    let mut defaults = HashMap::new();
    for (&id, script) in scripts {
        for instruction in script.instructions() {
            let initial = match commands.get(instruction.opcode).map(|command| command.name) {
                Some(b"INT") => Value::Integer(0),
                Some(b"FLT") => Value::Float(0.0),
                Some(b"STR") => Value::EMPTY,
                _ => continue,
            };
            let Some(arg) = script.arguments(instruction).first() else {
                continue;
            };
            let Ok(bytes) = destination_bytes(script, arg) else {
                continue;
            };
            let mut tokens = Expression::new(bytes);
            if let Some(Ok(Token::Variable {
                form: VariableForm::Scalar,
                slot,
                ..
            })) = tokens.next()
                && tokens.next().is_none()
                && !defaults.contains_key(&(id, slot))
            {
                defaults.try_reserve(1).map_err(Fault::Allocation)?;
                defaults.insert((id, slot), initial);
            }
        }
    }
    Ok(defaults)
}

/// The instruction before `pc`, which the VM has already fetched.
fn fetched(pc: Pc) -> Pc {
    Pc {
        index: pc.index.saturating_sub(1),
        ..pc
    }
}

/// The return address of the bottom call still on the stack, one past the
/// GOSUB that made it.
fn outermost_caller(frame: &Frame<'_>, callers: &[Frame<'_>]) -> Option<Pc> {
    if callers.is_empty() {
        return None;
    }
    callers.get(1).unwrap_or(frame).return_to
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_numeric_rules_survive_an_independent_precision_choice() {
        use crate::x87::Precision;
        use crate::ybn::{VariableInitial, VariableScope};
        let scripts = HashMap::new();
        let commands = Commands {
            reserved: 0,
            commands: vec![],
            trailing: &[],
        };
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![],
        };
        let variables = Variables {
            variables: vec![crate::ybn::Variable {
                scope: VariableScope::Global,
                extension: 0,
                script_id: 1,
                slot: 0x8000,
                dimensions: vec![4],
                initial: VariableInitial::Integer(0),
            }],
        };
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        };
        let mut index = b"V\x03\0@\0\x80F\x08\0".to_vec();
        index.extend(0.9f64.to_le_bytes());
        index.extend(b"F\x08\0");
        index.extend(0.9f64.to_le_bytes());
        index.extend(b"+\0\0)\x01\0\0");
        let mut sum = b"F\x08\0".to_vec();
        sum.extend(1.5f64.to_le_bytes());
        sum.extend_from_within(..);
        sum.extend(b"+\0\0");
        for version in [247, 290, 481, 500, 555] {
            for precision in [Precision::Bits24, Precision::Bits53] {
                let mut state = ymv::tests::state(&program, version);
                state.precision = precision;
                assert_eq!(
                    program
                        .evaluate(&state, 1, 3, b"M\x05\0'1.5'i\0\0")
                        .unwrap(),
                    Value::Integer(1),
                    "number: {version} {precision:?}"
                );
                assert_eq!(
                    program
                        .evaluate(&state, 1, 3, b"M\x0a\0'0xa08060'i\0\0")
                        .unwrap(),
                    Value::Integer(if version == 555 { 0xa08060 } else { 0 }),
                    "hexadecimal number: {version} {precision:?}"
                );
                // The integer stack truncates each operand with FISTP.
                assert_eq!(
                    program.evaluate(&state, 1, 1, &sum).unwrap(),
                    Value::Integer(2),
                    "mode: {version} {precision:?}"
                );
                for (cell, value) in [(0, 11), (1, 17)] {
                    let place = Place {
                        slot: 0x8000,
                        prefix: b'@',
                        selection: Selection::Cell([cell].into()),
                    };
                    program
                        .store(&mut state, 1, &place, Value::Integer(value))
                        .unwrap();
                }
                assert_eq!(
                    program.evaluate(&state, 1, 2, &index).unwrap(),
                    Value::Float(11.0),
                    "index: {version} {precision:?}"
                );
                let place = Place {
                    slot: 0x8000,
                    prefix: b'@',
                    selection: Selection::Cell([2].into()),
                };
                program
                    .store(
                        &mut state,
                        1,
                        &place,
                        Value::String(Bytes::Borrowed(b"0xa08060")),
                    )
                    .unwrap();
                assert_eq!(
                    program.read(&state, 1, &place).unwrap(),
                    Value::Integer(0),
                    "implicit string conversion: {version} {precision:?}"
                );
                // An integer variable receives a floating value through FISTP.
                program
                    .store(&mut state, 1, &place, Value::Float(f64::INFINITY))
                    .unwrap();
                assert_eq!(
                    program.read(&state, 1, &place).unwrap(),
                    Value::Integer(i64::MIN),
                    "conversion: {version} {precision:?}"
                );
            }
        }
    }

    #[test]
    fn argument_types_and_initializers_select_the_evaluator_stack() {
        // Types 1 and 3 select integer-stack entries, 2 and 4 floating ones.
        // YSVR string initializers use the mode-3 entry, on the integer stack.
        use crate::ybn::{VariableInitial, VariableScope};
        let mut fraction = b"F\x08\0".to_vec();
        fraction.extend(7.75f64.to_le_bytes());
        let mut initializer = fraction.clone();
        initializer.extend(b"s\0\0");
        let mut quotient = b"L\x08\0".to_vec();
        quotient.extend(5i64.to_le_bytes());
        quotient.extend(b"L\x08\0");
        quotient.extend(2i64.to_le_bytes());
        quotient.extend(b"/\0\0");
        let scripts = HashMap::new();
        let commands = Commands {
            reserved: 0,
            commands: vec![],
            trailing: &[],
        };
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![],
        };
        // A bare float variable is pushed onto the integer stack too. The
        // oracle gave 7 for @1001 = 7.75 in mode 3 in every build.
        let reference = b"H\x03\0@\x01\x80";
        let variable = |slot, initial| crate::ybn::Variable {
            scope: VariableScope::Global,
            extension: 0,
            script_id: 1,
            slot,
            dimensions: vec![],
            initial,
        };
        let variables = Variables {
            variables: vec![
                variable(0x8000, VariableInitial::StringExpression(&initializer)),
                variable(0x8001, VariableInitial::Float(7.75)),
                variable(0x8002, VariableInitial::StringExpression(reference)),
            ],
        };
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        };
        let text = Place {
            slot: 0x8000,
            prefix: b'$',
            selection: Selection::Scalar,
        };
        for version in [247, 290, 481, 500, 555] {
            let state = ymv::tests::state(&program, version);
            for value_type in [1, 3] {
                assert_eq!(
                    program.evaluate(&state, 1, value_type, &fraction).unwrap(),
                    Value::Integer(7),
                    "type {value_type}: {version}"
                );
            }
            // The floating stack loads integer literals with FILD, so they
            // divide as floats.
            for value_type in [2, 4] {
                assert_eq!(
                    program.evaluate(&state, 1, value_type, &quotient).unwrap(),
                    Value::Float(2.5),
                    "type {value_type}: {version}"
                );
            }
            for slot in [0x8000, 0x8002] {
                let text = Place {
                    slot,
                    ..text.clone()
                };
                assert_eq!(
                    program
                        .read(&state, 1, &text)
                        .unwrap()
                        .string()
                        .unwrap()
                        .get(),
                    b"7",
                    "initializer {slot:#x}: {version}"
                );
            }
        }
    }

    #[test]
    fn integer_parameter_register_keeps_its_value_for_a_zero_divisor() {
        // 481 and 555 divide the integer parameter register inline, without
        // the zero test of the variable handlers, and crash (Erewhon
        // 0x446c9e, 0x446cde). The VM keeps the register, as for a variable.
        let scripts = HashMap::new();
        let commands = Commands {
            reserved: 0,
            commands: vec![],
            trailing: &[],
        };
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![],
        };
        let variables = Variables { variables: vec![] };
        let destinations = [247, 290, 481, 500, 555].map(|version| {
            let slot = crate::ybn::registers(version).unwrap().parameters;
            let mut bytes = b"V\x03\0@".to_vec();
            bytes.extend(slot.to_le_bytes());
            bytes.extend(b"L\x08\0");
            bytes.extend(1i64.to_le_bytes());
            bytes.extend(b")\x01\0\0");
            (version, slot, bytes)
        });
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        };
        for (version, slot, destination) in &destinations {
            let mut state = ymv::tests::state(&program, *version);
            let place = Place {
                slot: *slot,
                prefix: b'@',
                selection: Selection::Cell([1].into()),
            };
            for (assignment, divisor, expected) in [(4, 0, 7), (5, 0, 7), (4, 2, 3), (5, 2, 1)] {
                program
                    .store(&mut state, 1, &place, Value::Integer(7))
                    .unwrap();
                let destination = program.destination(&state, 1, destination).unwrap();
                program
                    .assign(
                        &mut state,
                        1,
                        destination,
                        Value::Integer(divisor),
                        b"LET",
                        assignment,
                    )
                    .unwrap();
                assert_eq!(
                    program.read(&state, 1, &place).unwrap(),
                    Value::Integer(expected),
                    "{version}: assignment {assignment}, divisor {divisor}"
                );
            }
        }
    }

    #[test]
    fn caption_compensation_reaches_script_time_from_polling_and_input_rounds() {
        struct CaptionHost {
            on_poll: bool,
            inputs: usize,
            fired: bool,
            pause: u32,
            time: Time,
            text: Vec<u8>,
            fps_commands: usize,
            enabled: Vec<bool>,
        }
        impl CaptionHost {
            fn caption(&mut self) {
                if !self.fired {
                    self.time = Time {
                        elapsed_ms: 100,
                        game_ms: 90,
                        system_ms: 501,
                    };
                    self.pause = 7;
                    self.fired = true;
                }
            }
        }
        impl Host for CaptionHost {
            fn visual(&mut self, _site: Site, command: VisualCommand<'_>) -> io::Result<()> {
                assert_eq!(command.name, b"FPS");
                self.fps_commands += 1;
                Ok(())
            }

            fn word(&mut self, _: Site, text: &[u8]) -> io::Result<()> {
                self.text.extend(text);
                Ok(())
            }
            fn real_time(&self) -> bool {
                true
            }
            fn caption_pause_ms(&mut self) -> u32 {
                std::mem::take(&mut self.pause)
            }
            fn caption_pause_enabled(&mut self, enabled: bool) {
                self.enabled.push(enabled);
            }
            fn effect(&mut self, _: &Command<'_>, _: &Script, _: &[Argument]) -> Effect {
                Effect::Ignore
            }
            fn poll_time(&mut self) -> io::Result<Option<Time>> {
                if self.on_poll && !self.text.is_empty() {
                    self.caption();
                }
                Ok(Some(self.time))
            }
            fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
                if self.inputs != 0 {
                    self.caption();
                }
                self.inputs += 1;
                Ok(Some(InputFrame {
                    time: self.time,
                    display_size: (800, 600),
                    cursors: [(0, 0, false); 4],
                    keys: [false; INPUT_KEYS],
                    key_pressed: None,
                    mouse_pressed: None,
                    close_requested: false,
                    maximize_requested: None,
                    minimize_requested: None,
                }))
            }
        }
        let mut table = b"YSCM".to_vec();
        table.extend(555u32.to_le_bytes());
        table.extend([5, 0, 0, 0, 0, 0, 0, 0]);
        table.extend(b"WAIT\0\x01FRAME\0\0\0_\0\x01\0\0\0END\0\0FPS\0\0PRODUCT\0\x01COM\0\0\0");
        table.extend([0; 37 + 256]);
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![Label {
                name: b"SYSTEM_START",
                checksum: 0,
                instruction: 0,
                script_id: 1,
                if_depth: 0,
                loop_depth: 0,
            }],
        };
        let variables = Variables {
            variables: Vec::new(),
        };
        // Only PRODUCT COM=20011 turns the compensation on, and only in 555.
        let cases = [
            (555u32, &[][..], b"90"),
            (555, &[20011i16], b"83"),
            (555, &[20011, 20012], b"90"),
            (555, &[20012, 20011], b"83"),
            (481, &[20011], b"90"),
            (500, &[20011], b"90"),
        ];
        let cases = [true, false]
            .into_iter()
            .flat_map(|on_poll| cases.map(|case| (on_poll, case)))
            .flat_map(|case| (0..=4).map(move |index| (index, case)));
        for (index, (on_poll, (version, product, expected))) in cases {
            table[4..8].copy_from_slice(&version.to_le_bytes());
            let commands = Commands::read(&table).unwrap();
            let mut code = Vec::new();
            let mut data = Vec::<u8>::new();
            let mut args = Vec::new();
            for number in product {
                code.extend([4, 1, 0, 0]);
                args.push((5u32, data.len() as u32));
                data.extend(b"W\x02\0");
                data.extend(number.to_le_bytes());
            }
            // The text starts another poll, which reports the pause.
            code.extend([1, 1, 0, 0, 3, 0, 0, 0]);
            args.push((4, data.len() as u32));
            data.extend(b"B\x01\0\x01");
            if !on_poll {
                code.extend([0, 1, 0, 0]);
                args.push((4u32, data.len() as u32));
                data.extend(b"B\x01\0\x01");
            }
            code.extend([1, 1, 0, 0, 2, 0, 0, 0]);
            let mut timer = b"V\x03\0@\x01\0B\x01\0\x01)\x01\0\0".to_vec();
            timer[9] = index;
            args.push((timer.len() as u32, data.len() as u32));
            data.extend(timer);
            let mut bytes = b"YSTB".to_vec();
            for value in [
                version,
                code.len() as u32 / 4,
                code.len() as u32,
                12 * args.len() as u32,
                data.len() as u32,
                code.len() as u32,
                0,
            ] {
                bytes.extend(value.to_le_bytes());
            }
            bytes.extend(&code);
            for (size, offset) in args {
                bytes.extend([0, 0, 1, 0]);
                bytes.extend(size.to_le_bytes());
                bytes.extend(offset.to_le_bytes());
            }
            bytes.extend(data);
            bytes.resize(bytes.len() + code.len(), 0);
            let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
            let program = Program {
                scripts: &scripts,
                commands: &commands,
                labels: &labels,
                variables: &variables,
                script_index: None,
            };
            let mut host = CaptionHost {
                on_poll,
                inputs: 0,
                fired: false,
                pause: 0,
                time: Time::default(),
                text: Vec::new(),
                fps_commands: 0,
                enabled: Vec::new(),
            };
            assert_eq!(
                program.run(&mut host, Limits::default()).unwrap(),
                Stop::End
            );
            let expected = if index == 0 {
                b"501".as_slice()
            } else {
                expected
            };
            let text = [b"1".as_slice(), expected].concat();
            assert_eq!(host.text, text, "{on_poll} {version} {product:?}");
            assert_eq!(host.fps_commands, 1, "FPS reaches the live host");
            let switches = product.iter().map(|&com| com == 20011);
            let switches: Vec<_> = switches.filter(|_| version == 555).collect();
            assert_eq!(host.enabled, switches);
            assert_eq!(
                (host.time.elapsed_ms, host.time.game_ms, host.time.system_ms),
                (100, 90, 501)
            );
        }
    }

    #[test]
    fn bare_wait_stays_in_the_current_input_round() {
        struct RealTimeHost(usize);

        impl Host for RealTimeHost {
            fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
                Ok(())
            }

            fn real_time(&self) -> bool {
                true
            }

            fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
                self.0 += 1;
                Ok(Some(InputFrame {
                    time: Time::default(),
                    display_size: (800, 600),
                    cursors: [(0, 0, false); 4],
                    keys: [false; INPUT_KEYS],
                    key_pressed: None,
                    mouse_pressed: None,
                    close_requested: false,
                    maximize_requested: None,
                    minimize_requested: None,
                }))
            }
        }

        let mut table = b"YSCM\xe1\x01\0\0\x02\0\0\0\0\0\0\0WAIT\0\0END\0\0".to_vec();
        table.extend([0; 37 + 256]);
        let commands = Commands::read(&table).unwrap();
        let mut code = b"YSTB\xe1\x01\0\0".to_vec();
        for word in [2u32, 8, 0, 0, 8, 0] {
            code.extend(word.to_le_bytes());
        }
        code.extend([0, 0, 0, 0, 1, 0, 0, 0]);
        code.extend([0; 8]);
        let scripts = HashMap::from([(1, Script::read(code, &commands, Some(0)).unwrap())]);
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![Label {
                name: b"SYSTEM_START",
                checksum: 0,
                instruction: 0,
                script_id: 1,
                if_depth: 0,
                loop_depth: 0,
            }],
        };
        let variables = Variables {
            variables: Vec::new(),
        };
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        };
        let mut host = RealTimeHost(0);
        assert_eq!(
            program.run(&mut host, Limits::default()).unwrap(),
            Stop::End
        );
        assert_eq!(host.0, 1, "only the starting input round is needed");
    }

    // Runs a script of operandless commands and records the headless frames.
    struct Rounds {
        draws: bool,
        live: bool,
        now: i64,
        rounds: usize,
        frames: Vec<i64>,
        goal: usize,
    }

    impl Host for Rounds {
        fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
            Ok(())
        }

        fn draws(&self) -> bool {
            self.draws
        }

        fn real_time(&self) -> bool {
            self.live
        }

        fn headless_frame(&mut self, clock_ms: i64) -> io::Result<bool> {
            self.frames.push(clock_ms);
            Ok(self.frames.len() == self.goal)
        }

        fn effect(&mut self, _: &Command<'_>, _: &Script, _: &[Argument]) -> Effect {
            Effect::Ignore
        }

        fn poll_time(&mut self) -> io::Result<Option<Time>> {
            self.now += 50;
            Ok(Some(Time {
                elapsed_ms: self.now,
                game_ms: self.now,
                system_ms: self.now,
            }))
        }

        fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
            self.rounds += 1;
            let time = self.poll_time()?.unwrap();
            Ok(Some(InputFrame {
                time,
                display_size: (800, 600),
                cursors: [(0, 0, false); 4],
                keys: [false; INPUT_KEYS],
                key_pressed: None,
                mouse_pressed: None,
                close_requested: false,
                maximize_requested: None,
                minimize_requested: None,
            }))
        }
    }

    fn rounds(version: u16, code: &[u8], host: &mut impl Host) -> Stop {
        let mut table = b"YSCM".to_vec();
        table.extend(u32::from(version).to_le_bytes());
        table.extend([4, 0, 0, 0, 0, 0, 0, 0]);
        table.extend(b"WAIT\0\0END\0\0SHAKE\0\0RETURNCODE\0\0");
        table.extend([0; 37 + 256]);
        let commands = Commands::read(&table).unwrap();
        let mut bytes = b"YSTB".to_vec();
        bytes.extend(u32::from(version).to_le_bytes());
        if version < 300 {
            let size = 6 * code.len() as u32;
            for word in [size, 0, 32 + size] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.resize(32, 0);
            for &opcode in code {
                bytes.extend([opcode, 0, 1, 0, 0, 0]);
            }
        } else {
            let count = code.len() as u32;
            for word in [count, 4 * count, 0, 0, 4 * count, 0] {
                bytes.extend(word.to_le_bytes());
            }
            for &opcode in code {
                bytes.extend([opcode, 0, 0, 0]);
            }
            bytes.resize(bytes.len() + 4 * code.len(), 0);
        }
        let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![Label {
                name: b"SYSTEM_START",
                checksum: 0,
                instruction: 0,
                script_id: 1,
                if_depth: 0,
                loop_depth: 0,
            }],
        };
        let variables = Variables {
            variables: Vec::new(),
        };
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        };
        program.run(host, Limits::default()).unwrap()
    }

    #[test]
    fn a_headless_frame_is_taken_once_for_every_clock_value() {
        const WAIT: u8 = 0;
        const END: u8 = 1;
        const SHAKE: u8 = 2;
        let host = |draws, live, goal| Rounds {
            draws,
            live,
            now: 0,
            rounds: 0,
            frames: Vec::new(),
            goal,
        };
        let code = [SHAKE, WAIT, SHAKE, SHAKE, SHAKE, WAIT, SHAKE, SHAKE, END];
        for version in [290, 481, 555] {
            let mut headless = host(true, false, 0);
            assert_eq!(rounds(version, &code, &mut headless), Stop::End);
            assert_eq!(headless.frames, [0, FRAME_MS], "{version}");
            assert_eq!(headless.rounds, 0);

            let mut goal = host(true, false, 2);
            assert_eq!(rounds(version, &code, &mut goal), Stop::Frame);

            // Text output and the real-time window have no headless frames.
            let mut text = host(false, false, 1);
            assert_eq!(rounds(version, &code, &mut text), Stop::End);
            assert!(text.frames.is_empty());
        }
        let mut window = host(true, true, 1);
        let mut live = vec![SHAKE; 3000];
        live.push(END);
        assert_eq!(rounds(481, &live, &mut window), Stop::End);
        assert!(window.frames.is_empty() && window.now > 50);

        // The clock a busy 290 task advances is not a frame of its own.
        let mut busy = host(true, false, 1);
        assert_eq!(rounds(290, &live, &mut busy), Stop::End);
        assert!(busy.frames.is_empty());
    }

    #[test]
    fn live_text_wait_advances_sound_without_another_instruction() {
        struct TextWait {
            frames: usize,
            sound_ms: i64,
        }
        impl Host for TextWait {
            fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
                Ok(())
            }
            fn draws(&self) -> bool {
                true
            }
            fn real_time(&self) -> bool {
                true
            }
            fn native_text_frame(&mut self, _: i64, _: bool, _: bool) -> io::Result<u8> {
                Ok(1)
            }
            fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
                self.frames += 1;
                Ok((self.frames <= 5).then(|| InputFrame {
                    time: Time {
                        elapsed_ms: self.frames as i64 * 20,
                        game_ms: self.frames as i64 * 7,
                        system_ms: 1000 + self.frames as i64 * 20,
                    },
                    display_size: (800, 600),
                    cursors: [(0, 0, false); 4],
                    keys: [false; INPUT_KEYS],
                    key_pressed: None,
                    mouse_pressed: None,
                    close_requested: false,
                    maximize_requested: None,
                    minimize_requested: None,
                }))
            }
            fn sound_output_enabled(&self) -> bool {
                true
            }
            fn sound_output(&mut self, event: SoundOutput<'_>) -> io::Result<()> {
                if let SoundOutput::Advance { audio_ms } = event {
                    self.sound_ms = audio_ms;
                }
                Ok(())
            }
        }
        for version in [481, 500, 555] {
            let mut host = TextWait {
                frames: 0,
                sound_ms: 0,
            };
            rounds(version, &[3, 1], &mut host);
            assert_eq!(host.sound_ms, 1100, "version {version}");
        }
    }

    #[test]
    fn sound_follows_the_clock_while_all_tasks_wait_for_text() {
        struct Text {
            clock: i64,
            drawn: usize,
            frames: usize,
            frame_goal: usize,
            click_goal: usize,
            intervals: Vec<i64>,
        }
        impl Host for Text {
            fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
                Ok(())
            }
            fn draws(&self) -> bool {
                true
            }
            fn visual(&mut self, _: Site, _: VisualCommand<'_>) -> io::Result<()> {
                Ok(())
            }
            fn stop_at_click(&self) -> bool {
                true
            }
            fn headless_frame(&mut self, clock: i64) -> io::Result<bool> {
                self.clock = clock;
                self.frames += 1;
                Ok(self.frames == self.frame_goal)
            }
            fn native_text_frame(&mut self, clock: i64, _: bool, _: bool) -> io::Result<u8> {
                self.clock = clock;
                self.drawn += 1;
                Ok(if self.drawn == self.click_goal { 2 } else { 1 })
            }
            fn sound_output_enabled(&self) -> bool {
                true
            }
            fn sound_output(&mut self, event: SoundOutput<'_>) -> io::Result<()> {
                if let SoundOutput::Interval { game_ms, .. } = event {
                    self.intervals.push(game_ms);
                }
                Ok(())
            }
        }
        // RETURNCODE opens a text wait that nothing ends.
        for version in [481, 500, 555] {
            for (frame_goal, click_goal, expected) in [(4, 0, Stop::Frame), (0, 6, Stop::ClickWait)]
            {
                let mut host = Text {
                    clock: 0,
                    drawn: 0,
                    frames: 0,
                    frame_goal,
                    click_goal,
                    intervals: Vec::new(),
                };
                assert_eq!(rounds(version, &[3, 1], &mut host), expected);
                assert!(host.clock >= 3 * FRAME_MS, "{version}: {}", host.clock);
                let expected: Vec<i64> =
                    (0..=host.clock / FRAME_MS).map(|n| n * FRAME_MS).collect();
                assert_eq!(host.intervals, expected, "{version} {frame_goal}");
            }
        }
    }

    #[test]
    fn font_query_runs_without_a_renderer_and_can_leave_let_untouched() {
        struct FontHost {
            result: Option<VisualResult>,
            sets: usize,
            queries: usize,
        }

        impl Host for FontHost {
            fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
                Ok(())
            }

            fn visual(&mut self, _: Site, command: VisualCommand<'_>) -> io::Result<()> {
                assert_eq!(command.name, b"FONT");
                self.sets += 1;
                Ok(())
            }

            fn visual_query(
                &mut self,
                _: Site,
                cmd: VisualCommand<'_>,
            ) -> io::Result<VisualResult> {
                assert_eq!(cmd.name, b"FONTINFO");
                self.queries += 1;
                Ok(self.result.take().unwrap())
            }
        }

        let mut table =
            b"YSCM\xe1\x01\0\0\x03\0\0\0\0\0\0\0FONT\0\0FONTINFO\0\x01LET\0\0\0END\0\0".to_vec();
        table.extend([0; 37 + 256]);
        let commands = Commands::read(&table).unwrap();
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![Label {
                name: b"SYSTEM_START",
                checksum: 0,
                instruction: 0,
                script_id: 1,
                if_depth: 0,
                loop_depth: 0,
            }],
        };
        let variables = Variables {
            variables: Vec::new(),
        };
        for (kind, result) in [
            (0, VisualResult::Unchanged),
            (1, VisualResult::Text(b"Face".to_vec())),
            (3, VisualResult::Integer(31)),
        ] {
            let mut code = b"YSTB\xe1\x01\0\0".to_vec();
            for word in [3u32, 12, 12, 6, 12, 0] {
                code.extend(word.to_le_bytes());
            }
            code.extend([0, 0, 0, 0, 1, 1, 0, 0, 2, 0, 0, 0]);
            code.extend([0, 0, kind, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
            code.extend(b"H\x03\0@\xe8\x03");
            code.extend([0; 12]);
            let scripts = HashMap::from([(1, Script::read(code, &commands, Some(0)).unwrap())]);
            let program = Program {
                scripts: &scripts,
                commands: &commands,
                labels: &labels,
                variables: &variables,
                script_index: None,
            };
            let mut host = FontHost {
                result: Some(result),
                sets: 0,
                queries: 0,
            };
            let stop = program.run(&mut host, Limits::default());
            if kind == 0 {
                assert_eq!(stop.unwrap(), Stop::End);
            } else {
                assert!(stop.unwrap_err().to_string().contains("FONTINFO LET type"));
            }
            assert_eq!((host.sets, host.queries), (1, 1));
        }
    }

    #[test]
    fn backend_register_is_read_from_the_host() {
        struct BackendHost(bool, Vec<i64>);

        impl Host for BackendHost {
            fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
                Ok(())
            }

            fn draws(&self) -> bool {
                true
            }

            fn uses_texture_backend(&self) -> bool {
                self.0
            }

            fn visual(&mut self, _: Site, command: VisualCommand<'_>) -> io::Result<()> {
                let value = command.operand(b"A").unwrap().integer().unwrap();
                self.1.push(value);
                Ok(())
            }
        }

        let labels = Labels {
            buckets: [0; 256],
            labels: vec![Label {
                name: b"SYSTEM_START",
                checksum: 0,
                instruction: 0,
                script_id: 1,
                if_depth: 0,
                loop_depth: 0,
            }],
        };
        let variables = Variables {
            variables: Vec::new(),
        };
        for (version, slot) in [(481u32, 113), (500, 61), (555, 113)] {
            let mut table = b"YSCM".to_vec();
            table.extend(version.to_le_bytes());
            table.extend(b"\x02\0\0\0\0\0\0\0FONT\0\x01A\0\0\0END\0\0");
            let commands = Commands::read(&table).unwrap();

            let mut code = b"YSTB".to_vec();
            for word in [version, 2, 8, 12, 6, 8, 0] {
                code.extend(word.to_le_bytes());
            }
            code.extend([0, 1, 0, 0, 1, 0, 0, 0]);
            code.extend([0, 0, 3, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
            code.extend([b'H', 3, 0, b'@', slot, 0]);
            code.extend([0; 8]);
            let scripts = HashMap::from([(1, Script::read(code, &commands, Some(0)).unwrap())]);
            let program = Program {
                scripts: &scripts,
                commands: &commands,
                labels: &labels,
                variables: &variables,
                script_index: None,
            };
            for enabled in [false, true] {
                let mut host = BackendHost(enabled, Vec::new());
                assert_eq!(
                    program.run(&mut host, Limits::default()).unwrap(),
                    Stop::End
                );
                assert_eq!(host.1, [i64::from(enabled && version != 500)], "{version}");
            }
        }
    }

    #[test]
    fn indexes_one_scalar_default_per_script_and_slot() {
        let commands = Commands::read(b"YSCM\xe1\x01\0\0\x02\0\0\0\0\0\0\0INT\0\0STR\0\0").unwrap();
        let make_script = |opcodes: [u8; 2]| {
            let mut bytes = b"YSTB\xe1\x01\0\0".to_vec();
            for word in [2u32, 8, 24, 6, 8, 0] {
                bytes.extend(word.to_le_bytes());
            }
            for opcode in opcodes {
                bytes.extend([opcode, 1, 0, 0]);
            }
            for _ in 0..2 {
                bytes.extend([0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
            }
            bytes.extend(b"H\x03\0@\xe8\x03");
            bytes.extend([0; 8]);
            Script::read(bytes, &commands, Some(0)).unwrap()
        };
        let scripts = HashMap::from([(1, make_script([0, 1])), (2, make_script([1, 0]))]);
        let defaults = scalar_defaults(&scripts, &commands).unwrap();
        assert_eq!(defaults.len(), 2);
        assert_eq!(defaults[&(1, 1000)], Value::Integer(0));
        assert_eq!(defaults[&(2, 1000)], Value::EMPTY);
    }
    #[test]
    fn native_text_uses_live_key_counters_and_blocks_the_producer_until_ready() {
        #[derive(Default)]
        struct TextInputHost {
            frames: usize,
            time: Time,
            ready: bool,
            samples: Vec<(usize, i64, bool, bool)>,
            background: Vec<usize>,
            words: Vec<(usize, Vec<u8>)>,
        }
        impl Host for TextInputHost {
            fn word(&mut self, _: Site, bytes: &[u8]) -> io::Result<()> {
                self.words.push((self.frames, bytes.to_vec()));
                Ok(())
            }
            fn instruction(&mut self, _: Site, command: &Command<'_>) -> io::Result<()> {
                if command.name == b"DEBUGLIST" {
                    self.background.push(self.frames);
                }
                Ok(())
            }
            fn draws(&self) -> bool {
                true
            }
            fn real_time(&self) -> bool {
                true
            }
            fn poll_time(&mut self) -> io::Result<Option<Time>> {
                Ok(Some(self.time))
            }
            fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
                if self.frames == 6 {
                    return Ok(None);
                }
                self.frames += 1;
                self.time = Time {
                    elapsed_ms: self.frames as i64 * 10,
                    game_ms: self.frames as i64 * 7,
                    system_ms: 1000 + self.frames as i64,
                };
                let mut keys = [false; INPUT_KEYS];
                // Defaults stay held. Only the configured PAD-range indices
                // may drive this text wait; all six other bindings are reset.
                for key in [1, 13, 17] {
                    keys[key] = true;
                }
                keys[387] = matches!(self.frames, 2 | 3 | 5 | 6);
                keys[959] = matches!(self.frames, 2..=4);
                Ok(Some(InputFrame {
                    time: self.time,
                    display_size: (800, 600),
                    cursors: [(0, 0, true); 4],
                    keys,
                    key_pressed: None,
                    mouse_pressed: None,
                    close_requested: false,
                    maximize_requested: None,
                    minimize_requested: None,
                }))
            }
            fn native_text_frame(&mut self, clock: i64, click: bool, skip: bool) -> io::Result<u8> {
                self.samples.push((self.frames, clock, click, skip));
                if self.frames == 6 {
                    self.ready = true;
                    Ok(0)
                } else {
                    Ok(1)
                }
            }
        }
        let definitions: &[(&str, &[&str])] = &[
            ("TASK", &["ID", "#", "Z"]),
            (
                "TEXT",
                &[
                    "OUTPUTMODE",
                    "CLICKBUTTON",
                    "SKIPBUTTON",
                    "CLICKBUTTON2",
                    "CLICKBUTTON3",
                    "CLICKBUTTON4",
                    "SKIPBUTTON2",
                    "SKIPBUTTON3",
                    "SKIPBUTTON4",
                    "CLICK",
                ],
            ),
            ("WORD", &[""]),
            ("TASKEND", &["ID"]),
            ("END", &[]),
            ("WAIT", &["FRAME"]),
            ("DEBUGLIST", &[]),
            ("RETURNCODE", &[]),
        ];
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
        let labels = Labels {
            buckets: [0; 256],
            labels: vec![
                Label {
                    name: b"SYSTEM_START",
                    checksum: 0,
                    instruction: 0,
                    script_id: 1,
                    if_depth: 0,
                    loop_depth: 0,
                },
                Label {
                    name: b"BACKGROUND",
                    checksum: 0,
                    instruction: 6,
                    script_id: 1,
                    if_depth: 0,
                    loop_depth: 0,
                },
            ],
        };
        let variables = Variables {
            variables: Vec::new(),
        };
        for version in [481u32, 500] {
            let mut table = b"YSCM".to_vec();
            table.extend(version.to_le_bytes());
            table.extend((definitions.len() as u32).to_le_bytes());
            table.extend(0u32.to_le_bytes());
            for (name, fields) in definitions {
                table.extend(name.as_bytes());
                table.extend([0, fields.len() as u8]);
                for field in *fields {
                    table.extend(field.as_bytes());
                    table.extend([0, 0, 0]);
                }
            }
            table.extend([0; 37 + 256]);
            let commands = Commands::read(&table).unwrap();
            for use_returncode in [false, true] {
                let mut code = Vec::new();
                let mut descriptors = Vec::new();
                let mut data = Vec::new();
                let mut emit = |opcode, fields: Vec<(u16, u8, Vec<u8>)>| {
                    code.extend([opcode, fields.len() as u8, 0, 0]);
                    for (id, kind, value) in fields {
                        descriptors.extend(id.to_le_bytes());
                        descriptors.extend([kind, 0]);
                        descriptors.extend((value.len() as u32).to_le_bytes());
                        descriptors.extend((data.len() as u32).to_le_bytes());
                        data.extend(value);
                    }
                };
                emit(
                    0,
                    vec![
                        (0, 3, string(b"background")),
                        (1, 3, string(b"BACKGROUND")),
                        // Observe the producer before it can finish this round.
                        (2, 1, integer(2)),
                    ],
                );
                emit(
                    1,
                    [1, 387, 959, 0, 0, 0, 0, 0, 0]
                        .into_iter()
                        .enumerate()
                        .map(|(id, value)| (id as u16, 1, integer(value)))
                        .collect(),
                );
                if use_returncode {
                    emit(7, Vec::new());
                } else {
                    emit(1, vec![(9, 1, integer(1))]);
                }
                emit(2, vec![(0, 0, b"released".to_vec())]);
                emit(3, vec![(0, 3, string(b"background"))]);
                emit(4, Vec::new());
                // Background starts at instruction 6.
                for _ in 0..6 {
                    emit(6, Vec::new());
                    emit(5, vec![(0, 1, integer(1))]);
                }
                let mut bytes = b"YSTB".to_vec();
                for word in [
                    version,
                    code.len() as u32 / 4,
                    code.len() as u32,
                    descriptors.len() as u32,
                    data.len() as u32,
                    code.len() as u32,
                    0,
                ] {
                    bytes.extend(word.to_le_bytes());
                }
                bytes.extend(&code);
                bytes.extend(descriptors);
                bytes.extend(data);
                bytes.resize(bytes.len() + code.len(), 0);
                let scripts =
                    HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
                let program = Program {
                    scripts: &scripts,
                    commands: &commands,
                    labels: &labels,
                    variables: &variables,
                    script_index: None,
                };
                let mut host = TextInputHost::default();
                assert_eq!(
                    program.run(&mut host, Limits::default()).unwrap(),
                    Stop::End
                );
                if !use_returncode {
                    // TEXT CLICK only yields; nothing waits for the text.
                    assert_eq!(host.background, [1]);
                    assert_eq!(host.words, [(2, b"released".to_vec())]);
                    assert!(host.samples.is_empty());
                    continue;
                }
                assert!(host.ready);
                assert_eq!(host.background, [1, 2, 3, 4, 5]);
                assert_eq!(host.words, [(6, b"released".to_vec())]);
                // Click counts are 1,2,-1,1,2 in frames 2..6. Skip counts
                // are 1,2,3,-1,-2. One pass steps the text once.
                assert_eq!(
                    host.samples,
                    [
                        (2, 14, true, true),
                        (3, 21, false, true),
                        (4, 28, false, true),
                        (5, 35, true, false),
                        (6, 42, false, false),
                    ],
                    "version={version}"
                );
            }
        }
    }
}
