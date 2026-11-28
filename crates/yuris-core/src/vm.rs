//! Execution of decoded YBN scripts.

use std::collections::{HashMap, TryReserveError};
use std::fmt;
use std::io;
use std::num::NonZeroUsize;

use crate::ybn::{
    Argument, ArgumentKind, Command, Commands, Expression, Label, Labels, Script, Token,
    VariableForm, VariableInitial, VariableScope, Variables,
};

const STEP_LIMIT: usize = 100_000;
const CALL_LIMIT: usize = 128;

pub struct Program<'a> {
    pub scripts: &'a HashMap<u32, Script>,
    pub commands: &'a Commands<'a>,
    pub labels: &'a Labels<'a>,
    pub variables: &'a Variables<'a>,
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
            Fault::Variable(slot) => write!(f, "unresolved scalar variable {slot}"),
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

#[derive(Clone, Copy)]
enum Value<'a> {
    Integer(i64),
    String(&'a [u8]),
}

#[derive(Default)]
struct Frame<'a> {
    return_to: Option<Pc>,
    locals: HashMap<(u32, u16), Value<'a>>,
}

#[derive(Default)]
struct State<'a> {
    shared: HashMap<usize, Value<'a>>,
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
        let mut state = State::default();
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
                    let label = self.label(target).map_err(at)?;
                    let destination = self.label_pc(label).map_err(at)?;
                    if command.name == b"GO" {
                        if args.len() != 1 {
                            return Err(at(Fault::Unsupported("GO parameters")));
                        }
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
                            if args.len() != 1 {
                                return Err(at(Fault::Unsupported("GOSUB parameters")));
                            }
                            if state.callers.len() == CALL_LIMIT {
                                return Err(at(Fault::CallLimit));
                            }
                            state
                                .callers
                                .try_reserve(1)
                                .map_err(|error| at(Fault::Allocation(error)))?;
                            let callee = Frame {
                                return_to: Some(pc),
                                ..Frame::default()
                            };
                            state
                                .callers
                                .push(std::mem::replace(&mut state.frame, callee));
                            pc = destination;
                        }
                    }
                }
                b"RETURN" if args.is_empty() => {
                    pc = state
                        .frame
                        .return_to
                        .ok_or_else(|| at(Fault::Invalid("RETURN at root")))?;
                    state.frame = state
                        .callers
                        .pop()
                        .ok_or_else(|| at(Fault::Invalid("call stack")))?;
                }
                b"END" if args.is_empty() => return Ok(Stop::End),
                b"IF" => {
                    let [condition, alternative, end] = args else {
                        return Err(at(Fault::Unsupported("IF operand layout")));
                    };
                    if alternative.kind != ArgumentKind::Branch
                        || alternative.branch_target().is_some()
                    {
                        return Err(at(Fault::Unsupported("IF with alternatives")));
                    }
                    let end = end
                        .branch_target()
                        .ok_or_else(|| at(Fault::Invalid("IF end target")))?;
                    let end = instruction_index(script, pc.script, end).map_err(at)?;
                    match self
                        .evaluate(
                            &state,
                            pc.script,
                            expression_bytes(script, condition).map_err(at)?,
                        )
                        .map_err(at)?
                    {
                        Value::Integer(0) => pc.index = end,
                        Value::Integer(_) => {}
                        Value::String(_) => return Err(at(Fault::Invalid("IF condition type"))),
                    }
                }
                b"IFEND" if args.is_empty() => {}
                b"LET" | b"STR" => {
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
                        expression_bytes(script, destination).map_err(at)?,
                        value,
                        command.name == b"STR",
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
                            Value::String(b""),
                            false,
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
        let mut matches = self.labels.labels.iter().filter(|label| label.name == name);
        match (matches.next(), matches.next()) {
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

    fn declaration(
        &self,
        script: u32,
        slot: u16,
    ) -> Result<Option<(usize, &VariableInitial<'a>)>, Fault> {
        let mut candidates = self
            .variables
            .variables
            .iter()
            .enumerate()
            .filter(|(_, var)| {
                var.slot == slot
                    && (var.scope == VariableScope::Global
                        || var.scope == VariableScope::Static && u32::from(var.script_id) == script)
            });
        match (candidates.next(), candidates.next()) {
            (Some((index, var)), None) if var.dimensions.is_empty() => {
                Ok(Some((index, &var.initial)))
            }
            (None, None) => Ok(None),
            _ => Err(Fault::Variable(slot)),
        }
    }

    fn evaluate(
        &self,
        state: &State<'a>,
        script: u32,
        bytes: &'a [u8],
    ) -> Result<Value<'a>, Fault> {
        let mut stack = Vec::new();
        for token in Expression::new(bytes) {
            let value = match token.map_err(|_| Fault::Invalid("expression framing"))? {
                Token::Integer(value) => Value::Integer(value),
                Token::String { bytes, .. } => Value::String(bytes),
                Token::Variable {
                    form: VariableForm::Scalar,
                    prefix: b'@' | b'$',
                    slot,
                } => {
                    if let Some(value) = state.frame.locals.get(&(script, slot)) {
                        *value
                    } else if let Some((index, initial)) = self.declaration(script, slot)? {
                        match (state.shared.get(&index), initial) {
                            (Some(value), _) => *value,
                            (None, VariableInitial::Integer(value)) => Value::Integer(*value),
                            (None, VariableInitial::StringExpression([])) => Value::String(b""),
                            (None, VariableInitial::StringExpression(bytes)) => Value::String(
                                literal_string(bytes)
                                    .ok_or(Fault::Unsupported("string initializer"))?,
                            ),
                            _ => return Err(Fault::Unsupported("scalar initializer")),
                        }
                    } else {
                        return Err(Fault::Variable(slot));
                    }
                }
                Token::Operator(">=") => match (stack.pop(), stack.pop()) {
                    (Some(Value::Integer(rhs)), Some(Value::Integer(lhs))) => {
                        Value::Integer(i64::from(lhs >= rhs))
                    }
                    _ => return Err(Fault::Invalid("comparison operands")),
                },
                Token::Operator(operator) => return Err(Fault::Operator(operator)),
                Token::Raw { opcode, .. } => return Err(Fault::Token(opcode)),
                _ => return Err(Fault::Unsupported("expression token")),
            };
            if stack.len() == 8 {
                return Err(Fault::Unsupported("expression stack deeper than eight"));
            }
            stack.try_reserve(1).map_err(Fault::Allocation)?;
            stack.push(value);
        }
        match stack.as_slice() {
            [value] => Ok(*value),
            _ => Err(Fault::Invalid("expression result")),
        }
    }

    fn assign(
        &self,
        state: &mut State<'a>,
        script: u32,
        destination: &[u8],
        value: Value<'a>,
        declare: bool,
    ) -> Result<(), Fault> {
        let mut expression = Expression::new(destination);
        let Some(Ok(Token::Variable {
            form: VariableForm::Scalar,
            prefix,
            slot,
        })) = expression.next()
        else {
            return Err(Fault::Unsupported("assignment destination"));
        };
        if expression.next().is_some()
            || !matches!(
                (prefix, value),
                (b'@', Value::Integer(_)) | (b'$', Value::String(_))
            )
        {
            return Err(Fault::Invalid("scalar assignment type"));
        }
        let location = (script, slot);
        if let Some(local) = state.frame.locals.get_mut(&location) {
            *local = value;
        } else if let Some((index, initial)) = self.declaration(script, slot)? {
            if !matches!(
                (initial, value),
                (VariableInitial::Integer(_), Value::Integer(_))
                    | (VariableInitial::StringExpression(_), Value::String(_))
            ) {
                return Err(Fault::Invalid("declared scalar type"));
            }
            state.shared.try_reserve(1).map_err(Fault::Allocation)?;
            state.shared.insert(index, value);
        } else if declare {
            state
                .frame
                .locals
                .try_reserve(1)
                .map_err(Fault::Allocation)?;
            state.frame.locals.insert(location, value);
        } else {
            return Err(Fault::Variable(slot));
        }
        Ok(())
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
    if arg.kind != ArgumentKind::Expression || arg.assignment != 0 || arg.value_type > 3 {
        return Err(Fault::Unsupported("expression argument type or assignment"));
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
