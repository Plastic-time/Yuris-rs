use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::io::{self, BufWriter, Write};
use std::num::NonZeroUsize;
use std::path::Path;

use encoding_rs::SHIFT_JIS;
use yuris_core::vm::{Effect, Host, PreviewCall, Program, Site};
use yuris_core::ybn::{
    Argument, ArgumentKind, Command, Commands, Expression, Labels, Script, Token, VariableForm,
    Variables,
};

use crate::Result;
use crate::ybn::source::{COMMANDS, LABELS, Source, VARIABLES, script_id};

const DEFAULT_LINES: NonZeroUsize = NonZeroUsize::new(20).unwrap();

pub(crate) fn preview(game: &Path, options: &[OsString]) -> Result<()> {
    let mut max_lines = DEFAULT_LINES;
    let mut trace = false;
    let mut options = options.iter();
    while let Some(option) = options.next() {
        match option.to_str() {
            Some("--trace") => trace = true,
            Some("--max-lines") => {
                max_lines = options
                    .next()
                    .and_then(|value| value.to_str()?.parse().ok())
                    .ok_or("--max-lines requires a positive integer")?;
            }
            _ => return Err(format!("unknown run option {option:?}").into()),
        }
    }

    let mut source = Source::open(&game.join("pac").join("bn.ypf"))?;
    let Source::Packed(archive, members) = &source else {
        return Err("expected a packed script bundle at pac/bn.ypf".into());
    };
    let mut remaining = 64 * 1024 * 1024u64;
    for &index in members.values() {
        remaining = remaining
            .checked_sub(archive.entries()[index].unpacked_size.into())
            .ok_or("script bundle exceeds the 64 MiB preview limit")?;
    }

    let command_bytes = source.required(COMMANDS)?;
    let commands = Commands::read(&command_bytes)?;
    let label_bytes = source.required(LABELS)?;
    let labels = Labels::read(&label_bytes)?;
    let variable_bytes = source.required(VARIABLES)?;
    let variables = Variables::read(&variable_bytes)?;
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
    };
    let mut host = TextHost {
        stdout: BufWriter::new(io::stdout().lock()),
        stderr: io::stderr().lock(),
        trace,
        steps: 0,
        words: 0,
        commands: BTreeSet::new(),
        stubs: BTreeMap::new(),
    };
    let result = program.run(&mut host, max_lines);
    host.stdout.flush()?;
    writeln!(
        host.stderr,
        "executed {} instructions, {} commands, {} WORD records",
        host.steps,
        host.commands.len(),
        host.words
    )?;
    for (name, count) in host.stubs {
        writeln!(host.stderr, "stubbed {}: {count}", name.escape_ascii())?;
    }
    result?;
    Ok(())
}

struct TextHost<O, E> {
    stdout: O,
    stderr: E,
    trace: bool,
    steps: usize,
    words: usize,
    commands: BTreeSet<Vec<u8>>,
    stubs: BTreeMap<Vec<u8>, usize>,
}

impl<O, E> TextHost<O, E> {
    fn record_stub(&mut self, name: &[u8]) {
        if let Some(count) = self.stubs.get_mut(name) {
            *count += 1;
        } else {
            self.stubs.insert(name.to_vec(), 1);
        }
    }
}

impl<O: Write, E: Write> Host for TextHost<O, E> {
    fn word(&mut self, _site: Site, text: &[u8]) -> io::Result<()> {
        let text = SHIFT_JIS
            .decode_without_bom_handling_and_without_replacement(text)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid Shift-JIS in WORD")
            })?;
        writeln!(self.stdout, "{text}")?;
        self.words += 1;
        Ok(())
    }

    fn instruction(&mut self, site: Site, command: &Command<'_>) -> io::Result<()> {
        self.steps += 1;
        if !self.commands.contains(command.name) {
            self.commands.insert(command.name.to_vec());
        }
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

    fn preview_call(&mut self, target: &[u8], literal_pstr: Option<&[u8]>) -> PreviewCall {
        let action = match target {
            b"es.S.GO" if literal_pstr == Some(b"ES.FIRST") => PreviewCall::Jump(b"SCENARIO_MAIN"),
            b"MAC.BG"
            | b"es.SP.CG.SET"
            | b"es.SP.A.SET"
            | b"es.SP.X.SET"
            | b"es.SP.Y.SET"
            | b"es.SP.Z.SET"
            | b"es.SP.TR.SET"
            | b"es.SP.TP.SET"
            | b"es.SP.SET.SET"
            | b"es.WA.SET"
            | b"es.SP.WA.SET"
            | b"es.SP.NOP.SET"
            | b"es.SND"
            | b"es.BGMMODE.FLAG.SET"
            | b"es.MakeLog"
            | b"es.GSD.SAVE" => PreviewCall::Skip,
            _ => return PreviewCall::Bytecode,
        };
        self.record_stub(target);
        action
    }

    fn effect(&mut self, command: &Command<'_>, script: &Script, args: &[Argument]) -> Effect {
        let uses = |name: &[u8]| {
            args.iter().any(|arg| {
                command
                    .arguments
                    .get(usize::from(arg.id))
                    .is_some_and(|definition| definition.name == name)
            })
        };
        let (effect, name) = match command.name {
            b"CG" => (Effect::Ignore, b"CG".as_slice()),
            b"WINDOW" => (Effect::Ignore, b"WINDOW".as_slice()),
            b"ERROR" if args.len() == 1 && uses(b"COM_CG") => {
                (Effect::Ignore, b"ERROR.COM_CG".as_slice())
            }
            b"TASKINFO" if uses(b"SCRIPTPOS") && uses(b"LET") && args.len() == 3 => {
                (Effect::EmptyStringResult, b"TASKINFO.SCRIPTPOS".as_slice())
            }
            b"RETURNCODE" if args.iter().all(|arg| arg.kind == ArgumentKind::Descriptor) => {
                (Effect::Ignore, b"RETURNCODE".as_slice())
            }
            b"_" if is_opening_break(script, args) => {
                (Effect::Ignore, b"_ (opening break)".as_slice())
            }
            _ => return Effect::Unsupported,
        };
        self.record_stub(name);
        effect
    }
}

fn is_opening_break(script: &Script, args: &[Argument]) -> bool {
    let [arg] = args else {
        return false;
    };
    let Some(bytes) = script.argument_bytes(arg) else {
        return false;
    };
    let char_table = || Token::Variable {
        form: VariableForm::IndexBase,
        prefix: b'$',
        slot: 127,
    };
    Expression::new(bytes).map(|token| token.ok()).eq([
        char_table(),
        Token::Integer(239),
        Token::Operator("index"),
        char_table(),
        Token::Integer(243),
        Token::Operator("index"),
        Token::Operator("+"),
    ]
    .map(Some))
}
