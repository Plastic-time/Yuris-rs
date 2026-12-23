//! Real-time play computes some script loops at once. Headless runs
//! interpret every instruction, so both must report the same results.

use std::collections::HashMap;
use std::io;

use yuris_core::vm::{
    Host, INPUT_KEYS, InputFrame, Limits, Program, Site, Stop, Time, VisualCommand,
};
use yuris_core::ybn::{Command, CommandArgument, Commands, Label, Labels, Script, Variables};

const COUNTER: u16 = 48;
const TEXT: u16 = 55;
const NUMBER: u16 = 53;

fn token(kind: u8, bytes: &[u8]) -> Vec<u8> {
    let mut token = vec![kind];
    token.extend((bytes.len() as u16).to_le_bytes());
    token.extend(bytes);
    token
}

fn int(value: i64) -> Vec<u8> {
    token(b'L', &value.to_le_bytes())
}

fn text(value: &[u8]) -> Vec<u8> {
    token(b'M', &[b"'", value, b"'"].concat())
}

fn var(prefix: u8, slot: u16) -> Vec<u8> {
    let [a, b] = slot.to_le_bytes();
    token(b'H', &[prefix, a, b])
}

fn base(prefix: u8, slot: u16) -> Vec<u8> {
    let [a, b] = slot.to_le_bytes();
    token(b'V', &[prefix, a, b])
}

fn op(kind: u8) -> Vec<u8> {
    token(kind, if kind == b')' { &[0] } else { &[] })
}

fn parameter(prefix: u8, slot: u16, index: i64) -> Vec<u8> {
    [base(prefix, slot), int(index), op(b')')].concat()
}

enum Field {
    /// Argument name, value type, assignment operator, expression.
    Value(&'static [u8], u8, u8, Vec<u8>),
    /// Destination instruction, or none.
    Branch(Option<u32>),
}
use Field::{Branch, Value};

type Step = (&'static [u8], Vec<Field>);

fn number(name: &'static [u8], value: Vec<u8>) -> Field {
    Value(name, 1, 0, value)
}

fn string(name: &'static [u8], value: Vec<u8>) -> Field {
    Value(name, 3, 0, value)
}

fn set(command: &'static [u8], kind: u8, target: Vec<u8>, value: Vec<u8>) -> Step {
    (
        command,
        vec![
            Value(b"SET", kind, 0, target),
            Value(b"SET", kind, 0, value),
        ],
    )
}

fn add(slot: u16, amount: i64) -> Step {
    (
        b"LET",
        vec![
            Value(b"SET", 1, 1, var(b'@', slot)),
            Value(b"SET", 1, 0, int(amount)),
        ],
    )
}

fn when(condition: Vec<u8>, otherwise: Option<u32>, end: u32) -> Step {
    (
        b"IF",
        vec![
            number(b"SET", condition),
            Branch(otherwise),
            Branch(Some(end)),
        ],
    )
}

const COMMANDS: &[(&[u8], &[&[u8]])] = &[
    (b"INT", &[b"SET"]),
    (b"STR", &[b"SET"]),
    (b"LET", &[b"SET"]),
    (b"IF", &[b"SET"]),
    (b"ELSE", &[]),
    (b"IFBLEND", &[]),
    (b"IFEND", &[]),
    (b"LOOP", &[b"SET"]),
    (b"LOOPBREAK", &[]),
    (b"LOOPEND", &[]),
    (b"VARACT", &[b"COPY", b"SET", b"LET", b"POS", b"LENGTH"]),
    (b"GOSUB", &[b"#", b"PSTR", b"PSTR2", b"PSTR3", b"PINT"]),
    (b"FONT", &[b"A", b"B", b"C"]),
    (b"END", &[]),
];

/// The A, B and C operands of one FONT.
type Report = (Vec<u8>, Vec<u8>, i64);

struct Recorder {
    live: bool,
    instructions: usize,
    reports: Vec<Report>,
}

const NOW: Time = Time {
    elapsed_ms: 16,
    game_ms: 16,
    system_ms: 16,
};

impl Host for Recorder {
    fn real_time(&self) -> bool {
        self.live
    }

    fn draws(&self) -> bool {
        true
    }

    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn instruction(&mut self, _: Site, _: &Command<'_>) -> io::Result<()> {
        self.instructions += 1;
        Ok(())
    }

    fn visual(&mut self, _: Site, command: VisualCommand<'_>) -> io::Result<()> {
        let field = |name: &[u8]| command.operand(name).unwrap();
        self.reports.push((
            field(b"A").text().unwrap_or_default().to_vec(),
            field(b"B").text().unwrap_or_default().to_vec(),
            field(b"C").integer().unwrap(),
        ));
        Ok(())
    }

    fn poll_time(&mut self) -> io::Result<Option<Time>> {
        Ok(Some(NOW))
    }

    fn next_frame(&mut self) -> io::Result<Option<InputFrame>> {
        Ok(Some(InputFrame {
            time: NOW,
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

/// Runs the steps from instruction 0; the label F is instruction `label`.
fn run(version: u32, steps: &[Step], label: u32, live: bool) -> Recorder {
    let trailing = [0; 37 + 256];
    let commands = Commands {
        reserved: 0,
        commands: COMMANDS
            .iter()
            .map(|&(name, fields)| Command {
                name,
                arguments: fields
                    .iter()
                    .map(|&name| CommandArgument {
                        name,
                        type_code: 0,
                        flags: 0,
                    })
                    .collect(),
            })
            .collect(),
        trailing: &trailing,
    };
    let (mut code, mut arguments, mut data) = (Vec::new(), Vec::new(), Vec::new());
    for (name, fields) in steps {
        let opcode = COMMANDS
            .iter()
            .position(|(known, _)| known == name)
            .unwrap();
        code.extend([opcode as u8, fields.len() as u8, 0, 0]);
        for field in fields {
            let (id, kind, assignment, size, offset) = match field {
                Value(field, kind, assignment, bytes) => {
                    let id = COMMANDS[opcode].1.iter().position(|known| known == field);
                    let offset = data.len();
                    data.extend(bytes);
                    (id.unwrap(), *kind, *assignment, bytes.len() as u32, offset)
                }
                Branch(target) => (0, 0, 0, target.unwrap_or(0), 0),
            };
            arguments.extend((id as u16).to_le_bytes());
            arguments.extend([kind, assignment]);
            arguments.extend(size.to_le_bytes());
            arguments.extend((offset as u32).to_le_bytes());
        }
    }
    let count = steps.len() as u32;
    let mut bytes = b"YSTB".to_vec();
    for word in [
        version,
        count,
        code.len() as u32,
        arguments.len() as u32,
        data.len() as u32,
        4 * count,
        0,
    ] {
        bytes.extend(word.to_le_bytes());
    }
    for section in [code, arguments, data] {
        bytes.extend(section);
    }
    bytes.resize(bytes.len() + 4 * count as usize, 0);
    let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
    let labels = Labels {
        buckets: [0; 256],
        labels: [(b"SYSTEM_START".as_slice(), 0), (b"F", label)]
            .map(|(name, instruction)| Label {
                name,
                checksum: 0,
                instruction,
                script_id: 1,
                if_depth: 0,
                loop_depth: 0,
            })
            .into(),
    };
    let variables = Variables { variables: vec![] };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    let mut recorder = Recorder {
        live,
        instructions: 0,
        reports: Vec::new(),
    };
    let stop = program.run(&mut recorder, Limits::default()).unwrap();
    assert_eq!(stop, Stop::End);
    recorder
}

/// Both runs agree. Returns the reports and whether real-time play took
/// fewer instructions.
fn compare(steps: &[Step], label: u32) -> (Vec<Report>, bool) {
    let mut outcomes = [481, 555].map(|version| {
        let [headless, live] = [false, true].map(|live| run(version, steps, label, live));
        assert_eq!(headless.reports, live.reports, "{version}");
        (live.reports, live.instructions < headless.instructions)
    });
    assert_eq!(outcomes[0], outcomes[1]);
    std::mem::take(&mut outcomes[0])
}

fn call(texts: [&[u8]; 3], number_: i64) -> Step {
    let [a, b, c] = texts.map(text);
    (
        b"GOSUB",
        vec![
            string(b"#", text(b"F")),
            string(b"PSTR", a),
            string(b"PSTR2", b),
            string(b"PSTR3", c),
            number(b"PINT", int(number_)),
        ],
    )
}

const PIECE: u16 = 2001;
const OUT: u16 = 2002;
const FROM: u16 = 2003;
const LENGTH: u16 = 2004;
const FOUND: u16 = 2005;

fn varact(position: Vec<u8>, length: Vec<u8>) -> Step {
    (
        b"VARACT",
        vec![
            number(b"COPY", int(1)),
            string(b"SET", parameter(b'$', TEXT, 1)),
            string(b"LET", var(b'$', PIECE)),
            number(b"POS", position),
            number(b"LENGTH", length),
        ],
    )
}

fn piece_is_second_parameter() -> Vec<u8> {
    [var(b'$', PIECE), parameter(b'$', TEXT, 2), op(b'=')].concat()
}

fn replace(texts: [&[u8]; 3], count: i64) -> (Vec<Report>, bool) {
    let steps = [
        call(texts, count),
        set(b"STR", 3, var(b'$', PIECE), text(b"old")),
        set(b"STR", 3, var(b'$', OUT), text(b">")),
        (
            b"LOOP",
            vec![number(b"SET", parameter(b'@', NUMBER, 1)), Branch(Some(9))],
        ),
        varact(var(b'@', COUNTER), int(1)),
        when(piece_is_second_parameter(), None, 7),
        set(b"LET", 3, var(b'$', PIECE), parameter(b'$', TEXT, 3)),
        (b"IFEND", vec![]),
        set(
            b"LET",
            3,
            var(b'$', OUT),
            [var(b'$', OUT), var(b'$', PIECE), op(b'+')].concat(),
        ),
        (b"LOOPEND", vec![]),
        (
            b"FONT",
            vec![
                string(b"A", var(b'$', OUT)),
                string(b"B", var(b'$', PIECE)),
                number(b"C", var(b'@', COUNTER)),
            ],
        ),
        (b"END", vec![]),
    ];
    compare(&steps, 1)
}

#[test]
fn replacing_characters_matches_the_interpreter() {
    // 0x83 0x5c is one character whose second byte is a backslash.
    let path = b"a\\\x83\x5c\\b".as_slice();
    let (reports, shorter) = replace([path, b"\\", b"/"], 5);
    assert_eq!(reports[0].0, b">a/\x83\x5c/b");
    assert_eq!(reports[0].1, b"b");
    assert!(shorter);

    for (texts, count) in [
        ([path, b"\\", b""], 5),
        ([path, b"\\", b"//"], 2),
        ([path, b"", b"-"], 6),
        ([path, b"a\\", b"-"], 5),
        ([b"end\\".as_slice(), b"\\", b"/"], 4),
        ([b"cut\x83".as_slice(), b"\x83", b"?"], 4),
    ] {
        assert!(replace(texts, count).1, "{texts:?}");
    }
    // Past the text, and no turns at all: left to the interpreter.
    for (texts, count) in [([path, b"\\", b"/"], 40), ([path, b"\\", b"/"], 0)] {
        assert!(!replace(texts, count).1, "{texts:?} {count}");
    }
}

fn find(texts: [&[u8]; 2], from: i64, length: i64, count: i64) -> (i64, Vec<u8>, bool) {
    let position = || [var(b'@', FROM), var(b'@', COUNTER), op(b'+')].concat();
    let steps = [
        call([texts[0], texts[1], b""], count),
        set(b"STR", 3, var(b'$', PIECE), text(b"old")),
        set(b"INT", 1, var(b'@', FROM), int(from)),
        set(b"INT", 1, var(b'@', LENGTH), int(length)),
        set(b"INT", 1, var(b'@', FOUND), int(-7)),
        (
            b"LOOP",
            vec![number(b"SET", parameter(b'@', NUMBER, 1)), Branch(Some(11))],
        ),
        varact(position(), var(b'@', LENGTH)),
        when(piece_is_second_parameter(), None, 10),
        set(b"LET", 1, var(b'@', FOUND), position()),
        (b"LOOPBREAK", vec![]),
        (b"IFEND", vec![]),
        (b"LOOPEND", vec![]),
        (
            b"FONT",
            vec![
                string(b"A", var(b'$', PIECE)),
                string(b"B", var(b'$', PIECE)),
                number(b"C", var(b'@', FOUND)),
            ],
        ),
        (b"END", vec![]),
    ];
    let (reports, shorter) = compare(&steps, 1);
    (reports[0].2, reports[0].0.clone(), shorter)
}

#[test]
fn finding_text_matches_the_interpreter() {
    let path = b"dir\\\x83\x5csub\\file".as_slice();
    assert_eq!(find([path, b"\\"], 0, 1, 12), (4, b"\\".to_vec(), true));
    assert_eq!(find([path, b"\\"], 4, 1, 8), (9, b"\\".to_vec(), true));
    assert_eq!(find([path, b"sub"], 0, 3, 11), (6, b"sub".to_vec(), true));
    assert_eq!(find([path, b"zz"], 0, 2, 12), (-7, b"le".to_vec(), true));
    // Starting past the end, an empty search and negative positions.
    assert_eq!(find([path, b"x"], 60, 1, 3).0, -7);
    find([path, b""], 0, 0, 5);
    assert!(!find([path, b"d"], -3, 1, 6).2);
}

const CELLS: u16 = 2010;
const ROW: u16 = 2011;
const AT: u16 = 2012;

/// Marks `set_cells` in row 1, then walks from `start` in steps of `step`.
fn walk_steps(set_cells: &[i64], start: i64, step: i64, limit: i64) -> Vec<Step> {
    let columns = 12;
    let cell = |column: i64| [base(b'@', CELLS), int(1), op(b','), int(column), op(b')')].concat();
    let mut steps = vec![
        set(
            b"INT",
            1,
            [base(b'@', CELLS), int(3), op(b','), int(columns), op(b')')].concat(),
            int(0),
        ),
        set(b"INT", 1, var(b'@', ROW), int(1)),
        set(b"INT", 1, var(b'@', AT), int(start)),
    ];
    for &column in set_cells {
        steps.push(set(b"LET", 1, cell(column), int(1)));
    }
    let first = steps.len() as u32;
    let report = |value: Vec<u8>| {
        (
            b"FONT".as_slice(),
            vec![
                string(b"A", text(b"")),
                string(b"B", text(b"")),
                number(b"C", value),
            ],
        )
    };
    steps.extend([
        (
            b"LOOP".as_slice(),
            vec![number(b"SET", int(-1)), Branch(Some(first + 12))],
        ),
        when(
            [var(b'@', AT), int(limit), op(b'>')].concat(),
            None,
            first + 3,
        ),
        (b"LOOPBREAK", vec![]),
        (b"IFEND", vec![]),
        when(
            [
                base(b'@', CELLS),
                var(b'@', ROW),
                op(b','),
                var(b'@', AT),
                int(step),
                op(b'/'),
                op(b')'),
            ]
            .concat(),
            Some(first + 9),
            first + 11,
        ),
        report(var(b'@', COUNTER)),
        report(var(b'@', AT)),
        add(AT, step),
        (b"IFBLEND", vec![]),
        (b"ELSE", vec![]),
        add(AT, step),
        (b"IFEND", vec![]),
        (b"LOOPEND", vec![]),
        report(var(b'@', AT)),
        (b"END", vec![]),
    ]);
    steps
}

fn walk(set_cells: &[i64], start: i64, step: i64, limit: i64) -> (Vec<i64>, bool) {
    let (reports, shorter) = compare(&walk_steps(set_cells, start, step, limit), 0);
    (reports.iter().map(|report| report.2).collect(), shorter)
}

#[test]
fn stepping_over_zero_cells_matches_the_interpreter() {
    // Turn and position at each marked cell, then the final position.
    assert_eq!(
        walk(&[2, 3, 7], 1, 5, 40),
        (vec![3, 11, 4, 16, 8, 36, 41], true)
    );
    assert_eq!(walk(&[], 1, 5, 40), (vec![41], true));
    assert_eq!(walk(&[0], 1, 5, 4), (vec![1, 1, 6], false));
    assert_eq!(walk(&[], 9, 5, 4), (vec![9], false));
}

#[test]
#[should_panic(expected = "Index { slot: 2010, index: 12, length: 12 }")]
fn a_walk_past_the_array_still_fails_in_real_time() {
    run(481, &walk_steps(&[], 1, 5, 400), 0, true);
}

const ORDER: u16 = 2020;
const KIND: u16 = 2021;
const OWN: u16 = 2022;

/// Looks through both tables for entries that come before entry `own` and
/// have kind 3 or more, and reports each.
fn search_steps(order: &[i64], kind: &[i64], own: i64, count: i64, stop: bool) -> Vec<Step> {
    let cell = |table, index: Vec<u8>| [base(b'@', table), index, op(b')')].concat();
    let mut steps = vec![set(b"INT", 1, var(b'@', OWN), int(own))];
    for (table, values) in [(ORDER, order), (KIND, kind)] {
        steps.push(set(
            b"INT",
            1,
            cell(table, int(values.len() as i64)),
            int(0),
        ));
        for (index, &value) in values.iter().enumerate() {
            steps.push(set(b"LET", 1, cell(table, int(index as i64)), int(value)));
        }
    }
    let first = steps.len() as u32;
    let report = |value: Vec<u8>| {
        (
            b"FONT".as_slice(),
            vec![
                string(b"A", text(b"")),
                string(b"B", text(b"")),
                number(b"C", value),
            ],
        )
    };
    steps.extend([
        (
            b"LOOP".as_slice(),
            vec![number(b"SET", int(count)), Branch(Some(first + 7))],
        ),
        when(
            [
                cell(ORDER, var(b'@', COUNTER)),
                cell(ORDER, var(b'@', OWN)),
                op(b'<'),
            ]
            .concat(),
            None,
            first + 6,
        ),
        when(
            // 0x5a is >=.
            [cell(KIND, var(b'@', COUNTER)), int(3), op(b'Z')].concat(),
            None,
            first + 5,
        ),
        report(var(b'@', COUNTER)),
        if stop {
            (b"LOOPBREAK", vec![])
        } else {
            add(OWN, 0)
        },
        (b"IFEND", vec![]),
        (b"IFEND", vec![]),
        (b"LOOPEND", vec![]),
        report(int(-1)),
        (b"END", vec![]),
    ]);
    steps
}

/// The reported turns, and whether real-time play took fewer instructions.
fn search(order: &[i64], kind: &[i64], own: i64, count: i64, stop: bool) -> (Vec<i64>, bool) {
    let (reports, shorter) = compare(&search_steps(order, kind, own, count, stop), 0);
    (reports.iter().map(|report| report.2).collect(), shorter)
}

#[test]
fn passing_idle_turns_matches_the_interpreter() {
    let order = [0, 5, 9, 1, 2, 9, 3, 4, 8, 1];
    let kind = [0, 3, 3, 0, 4, 3, 2, 3, 3, 3];
    // Entry 0 is never looked at. Entries at or after 5 do not come first.
    assert_eq!(
        search(&order, &kind, 1, 9, false),
        (vec![4, 7, 9, -1], true)
    );
    assert_eq!(search(&order, &kind, 1, 9, true), (vec![4, -1], true));
    assert_eq!(search(&order, &kind, 0, 9, false), (vec![-1], true));
    assert_eq!(search(&order, &kind, 1, 1, false), (vec![-1], false));
    assert_eq!(search(&order, &kind, 1, 0, false), (vec![-1], false));
}

#[test]
#[should_panic(expected = "Index { slot: 2020, index: 3, length: 3 }")]
fn a_search_past_the_table_still_fails_in_real_time() {
    let table = [0, 0, 0];
    run(481, &search_steps(&table, &table, 1, 9, false), 0, true);
}

const NAMES: u16 = 2030;
const MAP: u16 = 2031;
const LINE: u16 = 2032;
const COLUMN: u16 = 2033;

fn cell(prefix: u8, table: u16, indices: &[Vec<u8>]) -> Vec<u8> {
    [base(prefix, table), indices.join(&op(b',')[..]), op(b')')].concat()
}

fn counter() -> Vec<u8> {
    var(b'@', COUNTER)
}

fn report(a: Vec<u8>, c: Vec<u8>) -> Step {
    (
        b"FONT",
        vec![string(b"A", a), string(b"B", text(b"")), number(b"C", c)],
    )
}

fn repeat(count: i64, end: usize) -> Step {
    (
        b"LOOP",
        vec![number(b"SET", int(count)), Branch(Some(end as u32))],
    )
}

/// `$names = a, bb, .., @map = {0 .. 5} x {0 .. 4}` and the row 2, set in a
/// call whose first number is 2.
fn tables() -> Vec<Step> {
    let mut steps = vec![
        call([b"bb", b"", b""], 2),
        set(b"STR", 3, cell(b'$', NAMES, &[int(5)]), text(b"")),
        set(b"INT", 1, cell(b'@', MAP, &[int(5), int(4)]), int(0)),
        set(b"INT", 1, var(b'@', LINE), int(2)),
        set(b"INT", 1, var(b'@', COLUMN), int(0)),
        set(b"INT", 1, var(b'@', FOUND), int(0)),
        set(b"STR", 3, var(b'$', PIECE), text(b"c")),
    ];
    for (index, name) in [b"a".as_slice(), b"", b"bb", b"c", b"bb"]
        .into_iter()
        .enumerate()
    {
        steps.push(set(
            b"LET",
            3,
            cell(b'$', NAMES, &[int(index as i64)]),
            text(name),
        ));
    }
    for (index, value) in [3, 0, 0, 7, 0, 0, 5, 1, 0, 2, 0, 2, 9, 9, 9, 9, 0, 0, 0, 1]
        .into_iter()
        .enumerate()
    {
        let index = index as i64;
        let place = cell(b'@', MAP, &[int(index / 4), int(index % 4)]);
        steps.push(set(b"LET", 1, place, int(value)));
    }
    steps
}

/// Counts the turns where the condition holds and reports each, or only the
/// first.
fn conditions(condition: Vec<u8>, count: i64, stop: bool) -> Vec<Step> {
    let mut steps = tables();
    let first = steps.len();
    steps.extend([
        repeat(count, first + 6),
        when(condition, None, first as u32 + 5),
        report(text(b"turn"), counter()),
        set(b"LET", 1, var(b'@', FOUND), counter()),
        if stop {
            (b"LOOPBREAK", vec![])
        } else {
            add(LINE, 0)
        },
        (b"IFEND", vec![]),
        (b"LOOPEND", vec![]),
        report(text(b"end"), var(b'@', FOUND)),
        (b"END", vec![]),
    ]);
    steps
}

fn turns(condition: Vec<u8>, count: i64, stop: bool) -> (Vec<i64>, bool) {
    let (reports, shorter) = compare(&conditions(condition, count, stop), 1);
    (reports.iter().map(|report| report.2).collect(), shorter)
}

#[test]
fn passing_false_turns_matches_the_interpreter() {
    let name = cell(b'$', NAMES, &[counter()]);
    let earlier = cell(b'$', NAMES, &[[counter(), int(1), op(b'-')].concat()]);
    let two = |left: Vec<u8>, right: Vec<u8>, kind| [left, right, op(kind)].concat();
    let wanted = parameter(b'$', TEXT, 1);
    // A list search: the first hit, every hit, and no hit.
    let search = two(wanted.clone(), name.clone(), b'=');
    assert_eq!(turns(search.clone(), 4, true), (vec![2, 2], true));
    assert_eq!(turns(search, 4, false), (vec![2, 4, 4], true));
    let held = two(var(b'$', PIECE), earlier.clone(), b'=');
    assert_eq!(turns(held.clone(), 5, true), (vec![4, 4], true));
    assert_eq!(turns(held, 3, true), (vec![0], true));
    assert_eq!(
        turns(two(name.clone(), text(b""), b'!'), 4, false),
        (vec![2, 3, 4, 4], true)
    );
    assert_eq!(
        turns(two(earlier, text(b"bb"), b'>'), 5, true),
        (vec![4, 4], true)
    );
    // One row of a table, picked by a call parameter, against a number.
    let picked = |row: Vec<u8>| cell(b'@', MAP, &[row, counter()]);
    for row in [parameter(b'@', NUMBER, 1), var(b'@', LINE)] {
        for (kind, limit, expected) in [
            (b'>', 0, vec![1, 3, 3]),
            (b'=', 0, vec![2, 2]),
            (b'!', 2, vec![2, 2]),
            (b'<', 1, vec![2, 2]),
            (b'Z', 2, vec![1, 3, 3]),
            (b'S', 0, vec![2, 2]),
            (b'>', 2, vec![0]),
        ] {
            let condition = two(picked(row.clone()), int(limit), kind);
            let (found, _) = turns(condition, 3, false);
            assert_eq!(found, expected, "{} {limit}", char::from(kind));
        }
    }
    // The counter picks the row, and the other side also moves.
    let down = cell(b'@', MAP, &[counter(), int(3)]);
    assert_eq!(
        turns(two(down, counter(), b'='), 4, false),
        (vec![1, 2, 2], true)
    );
    assert_eq!(
        turns(two(counter(), int(3), b'='), 4, true),
        (vec![3, 3], true)
    );
}

#[test]
fn a_changing_condition_matches_the_interpreter() {
    // The body moves the row that the next turns look at.
    let mut steps = conditions(
        [
            cell(b'@', MAP, &[var(b'@', LINE), counter()]),
            int(0),
            op(b'>'),
        ]
        .concat(),
        3,
        false,
    );
    let body = steps.len() - 5;
    steps[body] = add(LINE, 1);
    let (reports, _) = compare(&steps, 1);
    let turns: Vec<_> = reports.iter().map(|report| report.2).collect();
    assert_eq!(turns, [1, 2, 3, 3]);
}

#[test]
#[should_panic(expected = "Index { slot: 2030, index: 5, length: 5 }")]
fn a_list_search_past_the_list_still_fails_in_real_time() {
    let condition = [text(b"none"), cell(b'$', NAMES, &[counter()]), op(b'=')].concat();
    run(481, &conditions(condition, 9, true), 1, true);
}

/// Runs the LETs in a loop, then reports both tables and the variables.
fn assignments(lets: Vec<Step>, count: i64) -> Vec<Step> {
    let mut steps = tables();
    let end = steps.len() + lets.len() + 1;
    steps.push(repeat(count, end));
    steps.extend(lets);
    steps.push((b"LOOPEND", vec![]));
    for index in 0..20 {
        let place = cell(b'@', MAP, &[int(index / 4), int(index % 4)]);
        steps.push(report(cell(b'$', NAMES, &[int(index % 5)]), place));
    }
    for slot in [LINE, COLUMN, FOUND] {
        steps.push(report(var(b'$', PIECE), var(b'@', slot)));
    }
    steps.push((b"END", vec![]));
    steps
}

#[test]
fn assignment_loops_match_the_interpreter() {
    let less = |value: Vec<u8>, by| [value, int(by), op(b'-')].concat();
    let map = |row: Vec<u8>, column: Vec<u8>| cell(b'@', MAP, &[row, column]);
    let name = |index: Vec<u8>| cell(b'$', NAMES, &[index]);
    let column = || var(b'@', COLUMN);
    let row = || var(b'@', LINE);
    let number = |target, value| set(b"LET", 1, target, value);
    let words = |target, value| set(b"LET", 3, target, value);
    let loops = [
        // Clear a row, a column, and a list.
        (
            vec![number(map(less(row(), 1), less(counter(), 1)), int(0))],
            4,
            true,
        ),
        (vec![number(map(counter(), int(2)), int(-3))], 4, true),
        (vec![words(name(counter()), text(b""))], 4, true),
        // Copy a row to another one, through a variable.
        (
            vec![
                number(column(), less(counter(), 1)),
                number(map(int(4), column()), map(row(), column())),
                number(map(int(0), column()), map(int(4), column())),
            ],
            4,
            true,
        ),
        // Each turn reads what the last one wrote.
        (
            vec![number(
                map(int(1), counter()),
                map(int(1), less(counter(), 1)),
            )],
            3,
            true,
        ),
        (
            vec![words(name(counter()), name(less(counter(), 1)))],
            4,
            true,
        ),
        // Plain variables keep the last turn's value.
        (
            vec![
                number(var(b'@', FOUND), map(int(3), counter())),
                number(column(), counter()),
                words(var(b'$', PIECE), name(counter())),
            ],
            3,
            true,
        ),
        // The counter itself and a call parameter as values.
        (
            vec![
                number(map(int(0), less(counter(), 1)), counter()),
                words(name(less(counter(), 1)), parameter(b'$', TEXT, 1)),
            ],
            4,
            true,
        ),
        // Drop the first entries of ten lists at once, as the message log does.
        (
            (0..10)
                .map(|_| {
                    words(
                        name(less(counter(), 1)),
                        name([counter(), row(), op(b'+')].concat()),
                    )
                })
                .collect(),
            2,
            true,
        ),
        // Not when the loop moves that offset.
        (
            vec![
                words(
                    name(less(counter(), 1)),
                    name([counter(), row(), op(b'+')].concat()),
                ),
                number(row(), int(1)),
            ],
            2,
            false,
        ),
        // A variable carried over from the turn before is interpreted.
        (
            vec![
                number(map(int(0), column()), int(8)),
                number(column(), counter()),
            ],
            3,
            false,
        ),
        // So is a variable that holds a cell the loop then changes.
        (
            vec![
                number(var(b'@', FOUND), map(int(0), counter())),
                number(map(int(0), counter()), int(6)),
                number(map(int(1), counter()), var(b'@', FOUND)),
            ],
            3,
            false,
        ),
        (vec![add(FOUND, 2)], 3, false),
        (vec![number(column(), counter())], 0, false),
    ];
    for (index, (lets, count, faster)) in loops.into_iter().enumerate() {
        let (_, shorter) = compare(&assignments(lets, count), 1);
        assert_eq!(shorter, faster, "loop {index}");
    }
}

#[test]
#[should_panic(expected = "Index { slot: 2031, index: 4, length: 4 }")]
fn clearing_past_the_table_still_fails_in_real_time() {
    let clear = set(b"LET", 1, cell(b'@', MAP, &[int(1), counter()]), int(0));
    run(481, &assignments(vec![clear], 9), 1, true);
}

#[test]
fn a_loop_of_many_false_turns_matches_the_interpreter() {
    let late = [counter(), int(199_999), op(b'=')].concat();
    assert_eq!(turns(late, 200_000, false), (vec![199_999, 199_999], true));
}

/// Opens this many loops around one that only sets a variable.
fn nested(depth: usize) -> Vec<Step> {
    let mut steps = vec![set(b"INT", 1, var(b'@', FOUND), int(0))];
    for level in 0..=depth {
        steps.push(repeat(1, 2 * depth + 3 - level));
    }
    steps.push(set(b"LET", 1, var(b'@', FOUND), counter()));
    for _ in 0..=depth {
        steps.push((b"LOOPEND", vec![]));
    }
    steps.push((b"END", vec![]));
    steps
}

#[test]
fn a_full_loop_stack_runs_the_innermost_loop() {
    run(481, &nested(63), 0, true);
}

#[test]
#[should_panic(expected = "control nesting exceeds 64")]
fn a_loop_past_the_nesting_limit_still_fails_in_real_time() {
    run(481, &nested(64), 0, true);
}

#[test]
#[should_panic(expected = "LOOP range or count")]
fn a_loop_that_ends_before_it_starts_still_fails_in_real_time() {
    let first = set(b"INT", 1, var(b'@', FOUND), int(0));
    let steps = [first, add(FOUND, 0), repeat(2, 1), (b"END", vec![])];
    run(481, &steps, 0, true);
}
