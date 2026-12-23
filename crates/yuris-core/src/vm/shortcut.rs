//! Whole runs of the loops that E-ris scripts spend most of their time in,
//! computed at once: while a game starts, while it opens a menu such as the CG
//! gallery, and in every frame.
//!
//! A loop qualifies only when every instruction and expression has the exact
//! shape below and every variable is plain storage. Its result is then the
//! one the interpreter would reach: the same variables, loop counter and next
//! instruction. Anything else, including a step that would fail, is left to
//! the interpreter. The caller uses this for real-time play only, because
//! headless clocks count instructions.

use std::rc::Rc;

use super::native::{boundaries, copy};
use super::slots::SlotMap;
use super::storage::{self, Variable};
use super::value::{Bytes, MAX_TEXT, Place, Selection, Value};
use super::{FIRST_VARIABLE, Program, Register, State, named_argument, register};
use crate::ybn::{Argument, ArgumentKind, Command, Expression, Script, Token, VariableForm};

/// The parsed expressions of loops, by script, offset and size.
pub(super) type LoopTokens<'a> = SlotMap<(u32, u32, u32), Option<Rc<[Token<'a>]>>>;

struct Code<'p, 'a> {
    program: &'p Program<'a>,
    script: &'a Script,
    id: u32,
}

impl<'a> Code<'_, 'a> {
    fn at(&self, index: usize) -> Option<(&'a Command<'a>, &'a [Argument])> {
        let instruction = self.script.instructions().get(index)?;
        let command = self.program.commands.get(instruction.opcode)?;
        Some((command, self.script.arguments(instruction)))
    }

    fn named(&self, index: usize, name: &[u8]) -> Option<&'a [Argument]> {
        self.at(index)
            .filter(|(command, _)| command.name == name)
            .map(|(_, args)| args)
    }

    fn bare(&self, index: usize, name: &[u8]) -> Option<()> {
        self.named(index, name)?.is_empty().then_some(())
    }

    /// The tokens of an expression that has exactly `N` of them.
    fn tokens<const N: usize>(&self, arg: &Argument) -> Option<[Token<'a>; N]> {
        if arg.kind != ArgumentKind::Expression || !matches!(arg.value_type, 1..=3) {
            return None;
        }
        let mut tokens = Expression::new(self.script.argument_bytes(arg)?);
        let mut read = [const { None }; N];
        for slot in &mut read {
            *slot = Some(tokens.next()?.ok()?);
        }
        if tokens.next().is_some() {
            return None;
        }
        let mut read = read.into_iter().flatten();
        let all = std::array::from_fn(|_| read.next());
        all.iter().all(Option::is_some).then_some(())?;
        Some(all.map(|token| token.unwrap_or(Token::Integer(0))))
    }

    fn target(&self, arg: &Argument) -> Option<usize> {
        self.script.index_at_address(arg.branch_target()?)
    }

    /// The condition of an IF without an ELSE that ends at `end`.
    fn condition(&self, index: usize, end: usize) -> Option<&'a Argument> {
        let [condition, alternative, last] = self.named(index, b"IF")? else {
            return None;
        };
        (condition.assignment == 0
            && alternative.kind == ArgumentKind::Branch
            && alternative.branch_target().is_none()
            && self.target(last) == Some(end))
        .then_some(condition)
    }

    /// LET with the given compound operator, as destination slot and value.
    fn assignment(&self, index: usize, prefix: u8, operator: u8) -> Option<(u16, &'a Argument)> {
        let [destination, value] = self.named(index, b"LET")? else {
            return None;
        };
        if destination.assignment != operator || value.assignment != 0 {
            return None;
        }
        let [token] = self.tokens(destination)?;
        Some((scalar(&token, prefix)?, value))
    }

    /// The string a call parameter holds. The loops below never write one.
    fn parameter(&self, state: &State<'a>, tokens: &[Token<'_>]) -> Option<Bytes<'a>> {
        let [
            Token::Variable {
                form: VariableForm::IndexBase,
                prefix: b'$',
                slot,
            },
            Token::Integer(index),
            Token::Operator("index"),
        ] = tokens
        else {
            return None;
        };
        let place = Place {
            slot: *slot,
            prefix: b'$',
            selection: Selection::Cell([*index].into()),
        };
        if !matches!(
            register(state.layout, &place),
            Some((Register::Parameter, 2, _))
        ) {
            return None;
        }
        match self.program.read(state, self.id, &place).ok()? {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    /// `VARACT COPY=1 SET=$parameter LET=$piece POS=.. LENGTH=..`.
    fn copy_piece(&self, state: &State<'a>, index: usize) -> Option<Piece<'a>> {
        let (command, args) = self
            .at(index)
            .filter(|(command, args)| command.name == b"VARACT" && args.len() == 5)?;
        let arg = |name: &[u8]| {
            named_argument(command, args, name).filter(|argument| argument.assignment == 0)
        };
        let [Token::Integer(_)] = self.tokens(arg(b"COPY")?)? else {
            return None;
        };
        let source: [_; 3] = self.tokens(arg(b"SET")?)?;
        let [piece] = self.tokens(arg(b"LET")?)?;
        Some(Piece {
            source: self.parameter(state, &source)?,
            piece: scalar(&piece, b'$')?,
            position: arg(b"POS")?,
            length: arg(b"LENGTH")?,
        })
    }

    /// `$piece $parameter ==`, as the parameter's text.
    fn compared(
        &self,
        state: &State<'a>,
        condition: &'a Argument,
        piece: u16,
    ) -> Option<Bytes<'a>> {
        let tokens: [_; 5] = self.tokens(condition)?;
        (scalar(&tokens[0], b'$') == Some(piece) && tokens[4] == Token::Operator("=="))
            .then_some(())?;
        self.parameter(state, &tokens[1..4])
    }
}

struct Piece<'a> {
    source: Bytes<'a>,
    piece: u16,
    position: &'a Argument,
    length: &'a Argument,
}

fn scalar(token: &Token<'_>, wanted: u8) -> Option<u16> {
    match *token {
        Token::Variable {
            form: VariableForm::Scalar,
            prefix,
            slot,
        } if prefix == wanted && slot >= FIRST_VARIABLE => Some(slot),
        _ => None,
    }
}

fn is_loop_counter(state: &State<'_>, token: &Token<'_>) -> bool {
    matches!(*token, Token::Variable { form: VariableForm::Scalar, prefix: b'@', slot }
        if slot == state.layout.loop_counter)
}

fn variable<'s, 'a>(state: &'s State<'a>, slot: u16) -> Option<&'s Variable<'a>> {
    state.runtime_variable(slot).ok().flatten()
}

fn string<'a>(state: &State<'a>, slot: u16) -> Option<Bytes<'a>> {
    let variable = variable(state, slot).filter(|variable| variable.sizes().is_empty())?;
    match variable.flat_value(0) {
        Value::String(text) => Some(text.clone()),
        _ => None,
    }
}

fn integer(state: &State<'_>, slot: u16) -> Option<i64> {
    let variable = variable(state, slot).filter(|variable| variable.sizes().is_empty())?;
    match variable.flat_value(0) {
        Value::Integer(value) => Some(*value),
        _ => None,
    }
}

fn write<'a>(state: &mut State<'a>, slot: u16, value: Value<'a>) -> Option<()> {
    write_cell(state, slot, 0, value)
}

fn write_cell<'a>(state: &mut State<'a>, slot: u16, index: usize, value: Value<'a>) -> Option<()> {
    let variable = state.runtime_variables.as_mut()?.slots.get_mut(&slot)?;
    variable.data.as_mut()?.write_flat(index, value).ok()
}

/// Runs a counted loop from its LOOP instruction and returns the instruction
/// after it.
pub(super) fn counted<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    script: &'a Script,
    id: u32,
    start: usize,
    end: usize,
    count: i64,
) -> Option<usize> {
    let count = usize::try_from(count).ok().filter(|&count| count > 0)?;
    if end != start.checked_add(6)? {
        return None;
    }
    let code = Code {
        program,
        script,
        id,
    };
    let piece = code.copy_piece(state, start + 1)?;
    // No sampled caller runs past its text. This also bounds the work.
    if count > piece.source.get().len() || string(state, piece.piece).is_none() {
        return None;
    }
    code.bare(end, b"LOOPEND")?;
    replace(&code, state, &piece, start, count)
        .or_else(|| find(&code, state, &piece, start, count))?;
    Some(end + 1)
}

/// ```text
/// LOOP count
///   VARACT COPY SET=$text LET=$piece POS=@counter LENGTH=1
///   IF $piece == $from
///     LET $piece = $to
///   IFEND
///   LET $out = $out + $piece
/// LOOPEND
/// ```
fn replace<'a>(
    code: &Code<'_, 'a>,
    state: &mut State<'a>,
    piece: &Piece<'a>,
    start: usize,
    count: usize,
) -> Option<()> {
    let [position] = code.tokens(piece.position)?;
    let [Token::Integer(1)] = code.tokens(piece.length)? else {
        return None;
    };
    is_loop_counter(state, &position).then_some(())?;
    code.bare(start + 4, b"IFEND")?;
    let condition = code.condition(start + 2, start + 4)?;
    let from = code.compared(state, condition, piece.piece)?;
    let (slot, to) = code.assignment(start + 3, b'$', 0)?;
    (slot == piece.piece).then_some(())?;
    let to: [_; 3] = code.tokens(to)?;
    let to = code.parameter(state, &to)?;
    let (out, sum) = code.assignment(start + 5, b'$', 0)?;
    let sum: [_; 3] = code.tokens(sum)?;
    (out != piece.piece
        && scalar(&sum[0], b'$') == Some(out)
        && scalar(&sum[1], b'$') == Some(piece.piece)
        && sum[2] == Token::Operator("+"))
    .then_some(())?;

    let text = piece.source.get();
    let mut joined = string(state, out)?.get().to_vec();
    let mut starts = boundaries(text).peekable();
    let mut last: &[u8] = b"";
    for _ in 0..count {
        last = match starts.next() {
            Some(at) => &text[at..starts.peek().copied().unwrap_or(text.len())],
            None => b"",
        };
        if last == from.get() {
            last = to.get();
        }
        if last.len() > MAX_TEXT - joined.len().min(MAX_TEXT) {
            return None;
        }
        joined.extend_from_slice(last);
    }
    let (last, joined) = (copy(last).ok()?, Bytes::owned(joined).ok()?);
    write(state, piece.piece, Value::String(last))?;
    write(state, out, Value::String(joined))
}

/// ```text
/// LOOP count
///   VARACT COPY SET=$text LET=$piece POS=@from+@counter LENGTH=@length
///   IF $piece == $wanted
///     LET @found = @from + @counter
///     LOOPBREAK
///   IFEND
/// LOOPEND
/// ```
fn find<'a>(
    code: &Code<'_, 'a>,
    state: &mut State<'a>,
    piece: &Piece<'a>,
    start: usize,
    count: usize,
) -> Option<()> {
    let base = |argument| {
        let tokens: [_; 3] = code.tokens(argument)?;
        (is_loop_counter(state, &tokens[1]) && tokens[2] == Token::Operator("+"))
            .then(|| scalar(&tokens[0], b'@'))?
    };
    let from = base(piece.position)?;
    let [length] = code.tokens(piece.length)?;
    let length = scalar(&length, b'@')?;
    let condition = code.condition(start + 2, start + 5)?;
    let wanted = code.compared(state, condition, piece.piece)?;
    let (found, value) = code.assignment(start + 3, b'@', 0)?;
    (base(value) == Some(from)).then_some(())?;
    code.bare(start + 4, b"LOOPBREAK")?;
    code.bare(start + 5, b"IFEND")?;
    integer(state, found)?;
    let first = usize::try_from(integer(state, from)?).ok()?;
    let length = usize::try_from(integer(state, length)?).ok()?;

    let text = piece.source.get();
    let starts: Vec<usize> = boundaries(text).collect();
    let at = |index: usize| starts.get(index).copied().unwrap_or(text.len());
    let mut last: &[u8] = b"";
    let mut hit = None;
    for turn in 0..count {
        // POS counts from one, and so does the loop counter.
        let index = first.checked_add(turn)?;
        last = &text[at(index)..at(index.checked_add(length)?)];
        if last == wanted.get() {
            hit = Some(i64::try_from(index).ok()?.checked_add(1)?);
            break;
        }
    }
    let last = copy(last).ok()?;
    write(state, piece.piece, Value::String(last))?;
    if let Some(hit) = hit {
        write(state, found, Value::Integer(hit))?;
    }
    Some(())
}

/// Passes the leading turns of an endless loop that only step over zero
/// cells. `start` is the LOOP instruction, and the loop's next turn is about
/// to begin.
///
/// ```text
/// LOOP -1
///   IF @at > limit
///     LOOPBREAK
///   IFEND
///   IF @cells(@row, @at / step)
///     ..
///   ELSE
///     LET @at += step
///   IFEND
/// LOOPEND
/// ```
pub(super) fn skip_zero_cells<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    script: &'a Script,
    id: u32,
    start: usize,
    end: usize,
) -> Option<()> {
    let code = Code {
        program,
        script,
        id,
    };
    code.bare(start + 2, b"LOOPBREAK")?;
    code.bare(start + 3, b"IFEND")?;
    let (tail, body) = (end.checked_sub(3)?, start + 4);
    (tail > body).then_some(())?;
    code.bare(tail, b"ELSE")?;
    code.bare(end - 1, b"IFEND")?;
    code.bare(end, b"LOOPEND")?;
    let limit: [_; 3] = code.tokens(code.condition(start + 1, start + 3)?)?;
    let [at, Token::Integer(limit), Token::Operator(">")] = limit else {
        return None;
    };
    let at = scalar(&at, b'@')?;
    let [condition, alternative, last] = code.named(body, b"IF")? else {
        return None;
    };
    if condition.assignment != 0
        || code.target(alternative) != Some(tail)
        || code.target(last) != Some(end - 1)
    {
        return None;
    }
    let [
        Token::Variable {
            form: VariableForm::IndexBase,
            prefix: b'@',
            slot: cells,
        },
        row,
        Token::Operator(","),
        column,
        Token::Integer(step),
        Token::Operator("/"),
        Token::Operator("index"),
    ] = code.tokens(condition)?
    else {
        return None;
    };
    let (slot, added) = code.assignment(end - 2, b'@', 1)?;
    let [Token::Integer(added)] = code.tokens(added)? else {
        return None;
    };
    if cells < FIRST_VARIABLE
        || step <= 0
        || added != step
        || slot != at
        || scalar(&column, b'@') != Some(at)
    {
        return None;
    }
    let row = integer(state, scalar(&row, b'@')?)?;
    let mut value = integer(state, at).filter(|&value| value >= 0)?;
    let cells = variable(state, cells)?;
    let &[_, columns] = cells.sizes() else {
        return None;
    };
    let first = storage::cell(
        cells.sizes(),
        &Place {
            slot,
            prefix: b'@',
            selection: Selection::Cell([row, 0].into()),
        },
    )
    .ok()?;
    let mut turns = 0;
    while value <= limit && value / step < i64::from(columns) {
        let cell = first + (value / step) as usize;
        if *cells.flat_value(cell) != Value::Integer(0) {
            break;
        }
        value = value.checked_add(step)?;
        turns += 1;
    }
    if turns == 0 || !state.frame.blocks.can_pass(start, end, turns) {
        return None;
    }
    write(state, at, Value::Integer(value))?;
    state.frame.blocks.pass(turns);
    Some(())
}

/// Passes the turns of a counted loop that look at one table entry and do
/// nothing, up to its last turn. The loop's next turn is about to begin.
///
/// ```text
/// LOOP count
///   IF @order(@counter) < @order(@parameter)
///     IF @kind(@counter) >= wanted
///       ..
///     IFEND
///   IFEND
/// LOOPEND
/// ```
pub(super) fn skip_idle_turns<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    script: &'a Script,
    id: u32,
    start: usize,
    end: usize,
) -> Option<()> {
    let left = state.frame.blocks.turns_left(start, end)?;
    let code = Code {
        program,
        script,
        id,
    };
    let (outer, inner) = (end.checked_sub(1)?, end.checked_sub(2)?);
    (inner > start + 2).then_some(())?;
    code.bare(end, b"LOOPEND")?;
    code.bare(outer, b"IFEND")?;
    code.bare(inner, b"IFEND")?;
    let order: [_; 7] = code.tokens(code.condition(start + 1, outer)?)?;
    let kind: [_; 5] = code.tokens(code.condition(start + 2, inner)?)?;
    let [Token::Integer(wanted), Token::Operator(">=")] = kind[3..] else {
        return None;
    };
    let (orders, own) = (element(&order[..3])?, element(&order[3..6])?);
    let (kinds, column) = element(&kind[..3])?;
    if order[6] != Token::Operator("<")
        || orders.0 != own.0
        || !is_loop_counter(state, orders.1)
        || !is_loop_counter(state, column)
    {
        return None;
    }
    let own = integer(state, scalar(own.1, b'@')?)?;
    let orders = variable(state, orders.0)?;
    let kinds = variable(state, kinds)?;
    let value = |table: &Variable<'a>, index: i64| {
        let &[length] = table.sizes() else {
            return None;
        };
        let index = u32::try_from(index).ok().filter(|&index| index < length)?;
        match table.flat_value(index as usize) {
            Value::Integer(value) => Some(*value),
            _ => None,
        }
    };
    let own = value(orders, own)?;
    let first = state.frame.blocks.loop_counter();
    let turns = (0..left)
        .take_while(|turn| {
            let index = first + turn;
            // A turn that would fail is left to the interpreter.
            value(orders, index).is_some_and(|order| {
                order >= own || value(kinds, index).is_some_and(|kind| kind < wanted)
            })
        })
        .count();
    state.frame.blocks.pass(turns as i64);
    Some(())
}

/// `@table(@index)`, as the table's slot and the index.
fn element<'t, 'a>(tokens: &'t [Token<'a>]) -> Option<(u16, &'t Token<'a>)> {
    match tokens {
        [
            Token::Variable {
                form: VariableForm::IndexBase,
                prefix: b'@',
                slot,
            },
            index,
            Token::Operator("index"),
        ] if *slot >= FIRST_VARIABLE => Some((*slot, index)),
        _ => None,
    }
}

/// The most turns one instruction stands for, so that the window still
/// answers during a loop of millions.
const MOST_TURNS: i64 = 1 << 16;

/// One operand of a loop body as a function of the loop counter.
#[derive(Clone)]
enum Side<'a> {
    Fixed(Value<'a>),
    /// The counter plus this number.
    Counter(i64),
    Cells(Cells),
}

/// The table cell `first + step * counter`, inside its table for every
/// counter in `turns`.
#[derive(Clone)]
struct Cells {
    slot: u16,
    prefix: u8,
    first: i64,
    step: i64,
    turns: (i64, i64),
}

impl Cells {
    fn at(&self, counter: i64) -> Option<usize> {
        let (low, high) = self.turns;
        (low..=high)
            .contains(&counter)
            .then(|| usize::try_from(self.first + self.step * counter).ok())?
    }
}

/// What the loop's own LETs do to plain variables.
#[derive(Default)]
struct Scalars<'a> {
    /// Every variable the loop writes.
    written: Vec<u16>,
    /// Those this turn has already set, and to what.
    set: Vec<(u16, Side<'a>)>,
}

impl<'a> Code<'_, 'a> {
    fn expression(&self, state: &mut State<'a>, arg: &Argument) -> Option<Rc<[Token<'a>]>> {
        // The floating stack would convert the operands.
        if arg.kind != ArgumentKind::Expression || !matches!(arg.value_type, 1 | 3) {
            return None;
        }
        // Short loops come round thousands of times.
        let key = (self.id, arg.offset, arg.size);
        if let Some(tokens) = state.loop_tokens.get(&key) {
            return tokens.clone();
        }
        let tokens: Option<Rc<[_]>> = Expression::new(self.script.argument_bytes(arg)?)
            .map(Result::ok)
            .collect();
        state.loop_tokens.insert(key, tokens.clone());
        tokens
    }

    /// Reads one operand and any `number +` or `number -` after it.
    fn side(
        &self,
        state: &State<'a>,
        scalars: &Scalars<'a>,
        tokens: &mut &[Token<'a>],
    ) -> Option<Side<'a>> {
        let (token, rest) = tokens.split_first()?;
        *tokens = rest;
        let mut side = match token {
            Token::Integer(value) => Side::Fixed(Value::Integer(*value)),
            Token::String { bytes, .. } if !bytes.contains(&b'\\') => {
                Side::Fixed(Value::String(Bytes::Borrowed(bytes)))
            }
            token if is_loop_counter(state, token) => Side::Counter(0),
            &Token::Variable {
                form: VariableForm::Scalar,
                prefix: prefix @ (b'@' | b'$'),
                slot,
            } if slot >= FIRST_VARIABLE => {
                let set = scalars.set.iter().rev().find(|(known, _)| *known == slot);
                if let Some((_, side)) = set {
                    // A cell can change between the two reads.
                    if matches!(side, Side::Cells(_)) || !fits(state, slot, prefix) {
                        return None;
                    }
                    side.clone()
                } else if scalars.written.contains(&slot) {
                    return None;
                } else {
                    let variable = variable(state, slot).filter(|v| v.sizes().is_empty())?;
                    fits(state, slot, prefix).then_some(())?;
                    Side::Fixed(variable.flat_value(0).clone())
                }
            }
            &Token::Variable {
                form: VariableForm::IndexBase,
                prefix: prefix @ (b'@' | b'$'),
                slot,
            } => self.cells(state, scalars, prefix, slot, tokens)?,
            _ => return None,
        };
        while let [
            Token::Integer(by),
            Token::Operator(op @ ("+" | "-")),
            rest @ ..,
        ] = *tokens
        {
            let sum = |value: i64| match *op {
                "+" => value.checked_add(*by),
                _ => value.checked_sub(*by),
            };
            side = match side {
                Side::Fixed(Value::Integer(value)) => Side::Fixed(Value::Integer(sum(value)?)),
                Side::Counter(value) => Side::Counter(sum(value)?),
                _ => return None,
            };
            *tokens = rest;
        }
        // The counter plus a variable that the loop leaves alone.
        if let (Side::Counter(add), [by, Token::Operator("+"), rest @ ..]) = (&side, *tokens)
            && let Some(slot) = scalar(by, b'@')
            && !scalars.written.contains(&slot)
            && fits(state, slot, b'@')
            && variable(state, slot)?.sizes().is_empty()
        {
            side = Side::Counter(add.checked_add(integer(state, slot)?)?);
            *tokens = rest;
        }
        Some(side)
    }

    /// The indices of `base(slot) .. , .. index`, after the base.
    fn cells(
        &self,
        state: &State<'a>,
        scalars: &Scalars<'a>,
        prefix: u8,
        slot: u16,
        tokens: &mut &[Token<'a>],
    ) -> Option<Side<'a>> {
        let mut indices = Vec::new();
        loop {
            indices.push(match self.side(state, scalars, tokens)? {
                Side::Fixed(Value::Integer(value)) => (0, value),
                Side::Counter(value) => (1, value),
                _ => return None,
            });
            let (token, rest) = tokens.split_first()?;
            *tokens = rest;
            match token {
                Token::Operator(",") => {}
                Token::Operator("index") => break,
                _ => return None,
            }
        }
        if slot < FIRST_VARIABLE {
            let [(0, index)] = indices[..] else {
                return None;
            };
            let place = Place {
                slot,
                prefix,
                selection: Selection::Cell([index].into()),
            };
            let Some((Register::Parameter, ..)) = register(state.layout, &place) else {
                return None;
            };
            let value = self.program.read(state, self.id, &place).ok()?;
            return match (prefix, &value) {
                (b'@', Value::Integer(_)) | (b'$', Value::String(_)) => Some(Side::Fixed(value)),
                _ => None,
            };
        }
        let sizes = variable(state, slot)?.sizes();
        if sizes.len() != indices.len() || !fits(state, slot, prefix) {
            return None;
        }
        let (mut first, mut step) = (0i64, 0i64);
        let mut turns = (0, i64::from(u32::MAX));
        for ((moves, add), &size) in indices.into_iter().zip(sizes) {
            let size = i64::from(size);
            if moves == 1 {
                turns.0 = turns.0.max(add.checked_neg()?);
                turns.1 = turns.1.min(size.checked_sub(1)?.checked_sub(add)?);
            } else if !(0..size).contains(&add) {
                return None;
            }
            first = first.checked_mul(size)?.checked_add(add)?;
            step = step.checked_mul(size)?.checked_add(moves)?;
        }
        // Inside `turns` the cell is in the table, so this cannot overflow.
        Some(Side::Cells(Cells {
            slot,
            prefix,
            first,
            step,
            turns,
        }))
    }
}

/// Whether the variable's storage holds what its prefix promises.
fn fits(state: &State<'_>, slot: u16, prefix: u8) -> bool {
    variable(state, slot).is_some_and(|variable| match prefix {
        b'@' => variable.holds_integers(),
        _ => variable.holds_strings(),
    })
}

/// Passes the turns of a counted loop whose only IF is false, up to its last
/// turn. The loop's next turn is about to begin.
///
/// ```text
/// LOOP count
///   IF left == right
///     ..
///   IFEND
/// LOOPEND
/// ```
///
/// Each side is a number, a variable, a call parameter or a table cell that
/// the counter picks.
pub(super) fn skip_false_turns<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    script: &'a Script,
    id: u32,
    start: usize,
    end: usize,
) -> Option<()> {
    let left = state.frame.blocks.turns_left(start, end)?;
    let code = Code {
        program,
        script,
        id,
    };
    let last = end.checked_sub(1).filter(|&last| last > start + 1)?;
    code.bare(end, b"LOOPEND")?;
    code.bare(last, b"IFEND")?;
    let tokens = code.expression(state, code.condition(start + 1, last)?)?;
    let (&Token::Operator(compare), mut tokens) = tokens.split_last()? else {
        return None;
    };
    let holds = match compare {
        "==" => std::cmp::Ordering::is_eq,
        "!=" => std::cmp::Ordering::is_ne,
        "<" => std::cmp::Ordering::is_lt,
        ">" => std::cmp::Ordering::is_gt,
        "<=" => std::cmp::Ordering::is_le,
        ">=" => std::cmp::Ordering::is_ge,
        _ => return None,
    };
    let scalars = Scalars::default();
    let sides = [
        code.side(state, &scalars, &mut tokens)?,
        code.side(state, &scalars, &mut tokens)?,
    ];
    tokens.is_empty().then_some(())?;
    let mut tables = [None; 2];
    for (table, side) in tables.iter_mut().zip(&sides) {
        if let Side::Cells(cells) = side {
            *table = Some(variable(state, cells.slot)?);
        }
    }
    let order = |counter: i64| {
        let numbers = sides.each_ref().map(|side| match side {
            Side::Counter(add) => counter.checked_add(*add).map(Value::Integer),
            _ => None,
        });
        let value = |index: usize| match &sides[index] {
            Side::Fixed(value) => Some(value),
            Side::Counter(_) => numbers[index].as_ref(),
            // A turn that would fail is left to the interpreter.
            Side::Cells(cells) => Some(tables[index]?.flat_value(cells.at(counter)?)),
        };
        match (value(0)?, value(1)?) {
            (Value::Integer(a), Value::Integer(b)) => Some(a.cmp(b)),
            (Value::String(a), Value::String(b)) => Some(a.get().cmp(b.get())),
            _ => None,
        }
    };
    let first = state.frame.blocks.loop_counter();
    let turns = (0..left.min(MOST_TURNS))
        .take_while(|turn| order(first + turn).is_some_and(|order| !holds(order)))
        .count();
    state.frame.blocks.pass(turns as i64);
    Some(())
}

/// Runs a counted loop that only sets variables and table cells, from its
/// LOOP instruction, and returns the instruction after it.
///
/// ```text
/// LOOP count
///   LET @column = @counter - 1
///   LET @table(@row, @column) = 0
///   LET $table(@row, @counter) = $table(@other, @counter)
/// LOOPEND
/// ```
pub(super) fn assignments<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    script: &'a Script,
    id: u32,
    start: usize,
    end: usize,
    count: i64,
) -> Option<usize> {
    const MOST_LETS: usize = 16;
    if !(1..=MOST_TURNS).contains(&count) || !(2..=MOST_LETS + 1).contains(&(end - start)) {
        return None;
    }
    let code = Code {
        program,
        script,
        id,
    };
    code.bare(end, b"LOOPEND")?;
    let mut lets = Vec::with_capacity(end - start - 1);
    let mut scalars = Scalars::default();
    for index in start + 1..end {
        let [destination, value] = code.named(index, b"LET")? else {
            return None;
        };
        if destination.assignment != 0 || value.assignment != 0 {
            return None;
        }
        let destination = code.expression(state, destination)?;
        if let [
            Token::Variable {
                form: VariableForm::Scalar,
                slot,
                ..
            },
        ] = destination[..]
        {
            scalars.written.push(slot);
        }
        lets.push((destination, code.expression(state, value)?));
    }
    let mut moves = Vec::with_capacity(lets.len());
    for (destination, value) in &lets {
        let mut value = &value[..];
        let from = code.side(state, &scalars, &mut value)?;
        value.is_empty().then_some(())?;
        let (to, prefix) = match destination[..] {
            [
                Token::Variable {
                    form: VariableForm::Scalar,
                    prefix,
                    ..
                },
            ] => (scalar(&destination[0], prefix)?, prefix),
            [
                Token::Variable {
                    form: VariableForm::IndexBase,
                    prefix,
                    slot,
                },
                ..,
            ] if slot >= FIRST_VARIABLE => (slot, prefix),
            _ => return None,
        };
        let cells = if destination.len() == 1 {
            variable(state, to)?.sizes().is_empty().then_some(())?;
            None
        } else {
            let mut rest = &destination[1..];
            let Side::Cells(cells) = code.cells(state, &scalars, prefix, to, &mut rest)? else {
                return None;
            };
            rest.is_empty().then_some(())?;
            Some(cells)
        };
        let number = match &from {
            Side::Fixed(Value::Integer(_)) | Side::Counter(_) => true,
            Side::Fixed(Value::String(_)) => false,
            Side::Fixed(Value::Float(_)) => return None,
            Side::Cells(cells) => cells.prefix == b'@',
        };
        if !matches!((prefix, number), (b'@', true) | (b'$', false)) || !fits(state, to, prefix) {
            return None;
        }
        let from_cells = match &from {
            Side::Cells(cells) => Some(cells),
            _ => None,
        };
        if let Side::Counter(add) = from {
            add.checked_add(count)?;
        }
        // The last turn must be possible as well as the first.
        for cells in cells.iter().chain(from_cells) {
            cells.at(1)?;
            cells.at(count)?;
        }
        if cells.is_none() {
            scalars.set.push((to, from.clone()));
        }
        moves.push((to, cells, from));
    }
    for counter in 1..=count {
        for (to, cells, from) in &moves {
            // Later LETs know a plain variable's value, so only the last
            // turn has to store it.
            let index = match cells {
                Some(cells) => cells.at(counter)?,
                None if counter == count => 0,
                None => continue,
            };
            let value = match from {
                Side::Fixed(value) => value.clone(),
                Side::Counter(add) => Value::Integer(counter.checked_add(*add)?),
                Side::Cells(cells) => variable(state, cells.slot)?
                    .flat_value(cells.at(counter)?)
                    .clone(),
            };
            write_cell(state, *to, index, value)?;
        }
    }
    Some(end + 1)
}
