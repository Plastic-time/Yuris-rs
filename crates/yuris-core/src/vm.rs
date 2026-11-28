//! Execution of decoded YBN scripts.

use std::collections::{HashMap, TryReserveError};
use std::fmt;
use std::io;
use std::num::NonZeroUsize;

use crate::ybn::{
    Argument, ArgumentKind, Command, Commands, Expression, Label, Labels, RegisterLayout, Script,
    ScriptIndex, Token, Variables, registers,
};

mod calls;
mod control;
mod storage;
mod text;
mod value;
use calls::Parameters;
use control::Blocks;
use storage::{Declarations, Variable};
use value::{Place, Selection, Value};

const STEP_LIMIT: usize = 100_000;
const CALL_LIMIT: usize = 64;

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
}

impl fmt::Display for Site {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "yst{:05}.ybn:{:#x}", self.script, self.offset)
    }
}

/// Temporary host overrides for the text preview's startup and UI calls.
pub enum PreviewCall {
    Bytecode,
    Skip,
    Jump(&'static [u8]),
}

pub enum Effect {
    Unsupported,
    Ignore,
    EmptyStringResult,
}

pub trait Host {
    fn word(&mut self, site: Site, text: &[u8]) -> io::Result<()>;

    fn instruction(&mut self, _site: Site, _command: &Command<'_>) -> io::Result<()> {
        Ok(())
    }

    fn preview_call(&mut self, _target: &[u8], _literal_pstr: Option<&[u8]>) -> PreviewCall {
        PreviewCall::Bytecode
    }

    fn effect(&mut self, _command: &Command<'_>, _script: &Script, _args: &[Argument]) -> Effect {
        Effect::Unsupported
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    End,
    LineLimit,
}

#[derive(Debug)]
pub struct Error {
    instruction: Option<(Site, String)>,
    pub fault: Fault,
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
    StepLimit,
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
            Fault::StepLimit => write!(f, "reached the {STEP_LIMIT} instruction limit"),
            Fault::CallLimit => write!(f, "reached the {CALL_LIMIT} call depth limit"),
            Fault::Allocation(error) => write!(f, "cannot allocate VM state: {error}"),
            Fault::Host(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Copy)]
struct Pc {
    script: u32,
    index: usize,
}

#[derive(Default)]
struct Frame<'a> {
    return_to: Option<Pc>,
    locals: HashMap<(u32, u16), Variable<'a>>,
    parameters: Parameters<'a>,
    results: Parameters<'a>,
    blocks: Blocks,
}

struct State<'a> {
    declarations: Declarations<'a>,
    layout: RegisterLayout,
    shared: HashMap<usize, Variable<'a>>,
    frame: Frame<'a>,
    callers: Vec<Frame<'a>>,
}

impl<'a> Program<'a> {
    pub fn run(&self, host: &mut impl Host, max_lines: NonZeroUsize) -> Result<Stop, Error> {
        let entry = |fault| Error {
            instruction: None,
            fault,
        };
        let mut pc = self
            .label_pc(self.label(b"SYSTEM_START").map_err(entry)?)
            .map_err(entry)?;
        let version = self
            .scripts
            .get(&pc.script)
            .ok_or_else(|| entry(Fault::MissingScript(pc.script)))?
            .header
            .version;
        let mut state = State {
            declarations: Declarations::new(self.variables, self.script_index).map_err(entry)?,
            layout: registers(version)
                .ok_or_else(|| entry(Fault::Unsupported("register layout")))?,
            shared: HashMap::new(),
            frame: Frame::default(),
            callers: Vec::new(),
        };
        let mut words = 0;
        for step in 0..=STEP_LIMIT {
            let script = self
                .scripts
                .get(&pc.script)
                .ok_or_else(|| entry(Fault::MissingScript(pc.script)))?;
            let Some(instruction) = script.instructions().get(pc.index) else {
                return Err(entry(Fault::Invalid("fallthrough at end of script")));
            };
            let site = Site {
                script: pc.script,
                offset: instruction.offset,
                line: instruction.line,
            };
            let command = self
                .commands
                .get(instruction.opcode)
                .ok_or_else(|| entry(Fault::Invalid("command table for script")))?;
            let at = |fault| Error {
                instruction: Some((site, command.name.escape_ascii().to_string())),
                fault,
            };
            if step == STEP_LIMIT {
                return Err(at(Fault::StepLimit));
            }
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
                    host.word(site, text)
                        .map_err(|error| at(Fault::Host(error)))?;
                    words += 1;
                    if words == max_lines.get() {
                        return Ok(Stop::LineLimit);
                    }
                }
                b"_" => {
                    let [arg] = args else {
                        return Err(at(Fault::Invalid("text expression operands")));
                    };
                    let text = self
                        .evaluate(
                            &state,
                            pc.script,
                            expression_bytes(script, arg).map_err(at)?,
                        )
                        .and_then(Value::string)
                        .map_err(at)?;
                    let printable = text::printable(text.get()).map_err(at)?;
                    if !printable.is_empty() {
                        host.word(site, &printable)
                            .map_err(|error| at(Fault::Host(error)))?;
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
                            expression_bytes(script, target).map_err(at)?,
                        )
                        .map_err(at)?;
                    let Value::String(target) = value else {
                        return Err(at(Fault::Invalid("jump operand type")));
                    };
                    let label = self.label(target.get()).map_err(at)?;
                    let destination = self.label_pc(label).map_err(at)?;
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
                    let literal_pstr = named_argument(command, args, b"PSTR")
                        .and_then(|arg| expression_bytes(script, arg).ok())
                        .and_then(literal_string);
                    match host.preview_call(label.name, literal_pstr) {
                        PreviewCall::Skip => {}
                        PreviewCall::Jump(name) => {
                            pc = self.label_pc(self.label(name).map_err(at)?).map_err(at)?;
                        }
                        PreviewCall::Bytecode => {
                            let parameters = self
                                .call_parameters(&state, script, pc.script, command, args, false)
                                .map_err(at)?;
                            if state.callers.len() == CALL_LIMIT {
                                return Err(at(Fault::CallLimit));
                            }
                            state
                                .callers
                                .try_reserve(1)
                                .map_err(|error| at(Fault::Allocation(error)))?;
                            let callee = Frame {
                                return_to: Some(pc),
                                parameters,
                                ..Frame::default()
                            };
                            state
                                .callers
                                .push(std::mem::replace(&mut state.frame, callee));
                            pc = destination;
                        }
                    }
                }
                b"RETURN" => {
                    let results = self
                        .call_parameters(&state, script, pc.script, command, args, true)
                        .map_err(at)?;
                    pc = state
                        .frame
                        .return_to
                        .ok_or_else(|| at(Fault::Invalid("RETURN at root")))?;
                    state.frame = state
                        .callers
                        .pop()
                        .ok_or_else(|| at(Fault::Invalid("call stack")))?;
                    state.frame.results = results;
                }
                b"END" if args.is_empty() => return Ok(Stop::End),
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
                    let end = end
                        .branch_target()
                        .ok_or_else(|| at(Fault::Invalid("IF end target")))?;
                    let end = instruction_index(script, pc.script, end).map_err(at)?;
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
                            expression_bytes(script, condition).map_err(at)?,
                        )
                        .map_err(at)?;
                    if value.int().map_err(at)? == 0 {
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
                                expression_bytes(script, arg).map_err(at)?,
                            )
                            .and_then(|value| value.int())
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
                                expression_bytes(script, arg).map_err(at)?,
                            )
                            .and_then(|value| value.int())
                            .map_err(at)?,
                        None => -1,
                    };
                    pc.index = state
                        .frame
                        .blocks
                        .enter_loop(instruction.index as usize, end, count)
                        .map_err(at)?;
                }
                b"LOOPEND" if args.is_empty() => {
                    pc.index = state
                        .frame
                        .blocks
                        .next_iteration(instruction.index as usize)
                        .map_err(at)?;
                }
                b"LET" | b"INT" | b"FLT" | b"STR" | b"VAR" => {
                    let [destination, value] = args else {
                        return Err(at(Fault::Unsupported("assignment operand layout")));
                    };
                    let value = self
                        .evaluate(
                            &state,
                            pc.script,
                            expression_bytes(script, value).map_err(at)?,
                        )
                        .map_err(at)?;
                    self.assign(
                        &mut state,
                        pc.script,
                        destination_bytes(script, destination).map_err(at)?,
                        value,
                        command.name,
                        destination.assignment,
                    )
                    .map_err(at)?;
                }
                _ => match host.effect(command, script, args) {
                    Effect::Ignore => {}
                    Effect::EmptyStringResult => {
                        let dest = named_argument(command, args, b"LET")
                            .ok_or_else(|| at(Fault::Invalid("host result destination")))?;
                        self.assign(
                            &mut state,
                            pc.script,
                            expression_bytes(script, dest).map_err(at)?,
                            Value::EMPTY,
                            b"LET",
                            0,
                        )
                        .map_err(at)?;
                    }
                    Effect::Unsupported => {
                        return Err(at(Fault::Unsupported("command or operands")));
                    }
                },
            }
        }
        Err(entry(Fault::StepLimit))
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
        bytes: &'a [u8],
    ) -> Result<Value<'a>, Fault> {
        let read = |place: &Place| self.read(state, script, place);
        value::evaluate(bytes, read)?.value(read)
    }

    fn read(&self, state: &State<'a>, script: u32, place: &Place) -> Result<Value<'a>, Fault> {
        let slot = place.slot;
        if !matches!(place.prefix, b'@' | b'$' | b'#' | b'`') {
            return Err(Fault::Unsupported("variable reference"));
        }
        if slot == state.layout.characters && place.prefix == b'$' {
            return storage::character(place);
        }
        if slot == state.layout.loop_counter && place.selection == Selection::Scalar {
            return Ok(Value::Integer(state.frame.blocks.loop_counter()));
        }
        for (base, registers) in [
            (state.layout.parameters, &state.frame.parameters),
            (state.layout.returns, &state.frame.results),
        ] {
            if let Some(field) = slot.checked_sub(base).filter(|&offset| offset < 4) {
                return registers.get(field, place, state.layout.slots);
            }
        }
        if let Some(value) = state.frame.locals.get(&(script, slot)) {
            return value.read(place);
        }
        let index = state
            .declarations
            .find(script, slot)?
            .ok_or(Fault::Variable(slot))?;
        if let Some(value) = state.shared.get(&index) {
            return value.read(place);
        }
        storage::cell(state.declarations.dimensions(index), place)?;
        state.declarations.initial(index)
    }

    fn assign(
        &self,
        state: &mut State<'a>,
        script: u32,
        destination: &'a [u8],
        value: Value<'a>,
        command: &[u8],
        assignment: u8,
    ) -> Result<(), Fault> {
        let place =
            value::evaluate(destination, |place| self.read(state, script, place))?.place()?;
        let slot = place.slot;
        let location = (script, slot);
        if command != b"LET" {
            let default = match command {
                b"INT" => Value::Integer(value.int()?),
                b"FLT" => Value::Float(value.float()?),
                b"STR" => Value::String(value.string()?),
                _ => value,
            };
            let var = Variable::new(&storage::dimensions(&place)?, default)?;
            state
                .frame
                .locals
                .try_reserve(1)
                .map_err(Fault::Allocation)?;
            state.frame.locals.insert(location, var);
            return Ok(());
        }
        let value = match assignment {
            0 => value,
            1 | 2 => value::binary(
                if assignment == 1 { "+" } else { "-" },
                self.read(state, script, &place)?,
                value,
            )?,
            _ => return Err(Fault::Unsupported("assignment operator")),
        };
        if let Some(local) = state.frame.locals.get_mut(&location) {
            return local.write(&place, value);
        }
        let index = state
            .declarations
            .find(script, slot)?
            .ok_or(Fault::Variable(slot))?;
        if let Some(variable) = state.shared.get_mut(&index) {
            return variable.write(&place, value);
        }
        let mut variable = Variable::new(
            state.declarations.dimensions(index),
            state.declarations.initial(index)?,
        )?;
        variable.write(&place, value)?;
        state.shared.try_reserve(1).map_err(Fault::Allocation)?;
        state.shared.insert(index, variable);
        Ok(())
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
            let value = self.evaluate(state, script_id, expression_bytes(script, arg)?)?;
            values.put(name, result, state.layout, value)?;
        }
        Ok(values)
    }
}

fn instruction_index(script: &Script, id: u32, address: u32) -> Result<usize, Fault> {
    script
        .instructions()
        .binary_search_by_key(&address, |inst| script.instruction_address(inst))
        .map_err(|_| Fault::Address(id, address))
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
    if arg.kind != ArgumentKind::Expression || arg.value_type > 3 {
        return Err(Fault::Unsupported("expression argument type"));
    }
    script
        .argument_bytes(arg)
        .ok_or(Fault::Invalid("expression payload"))
}

fn literal_string(bytes: &[u8]) -> Option<&[u8]> {
    let mut expression = Expression::new(bytes);
    match (expression.next(), expression.next()) {
        (Some(Ok(Token::String { bytes, .. })), None) => Some(bytes),
        _ => None,
    }
}
