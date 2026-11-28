use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::io::Write;

use encoding_rs::SHIFT_JIS;
use yuris_core::ybn::{
    Argument, ArgumentKind, Commands, Expression, Labels, Script, ScriptIndex, ScriptIndexEntry,
    Token, VariableForm, VariableInitial, VariableScope, Variables,
};

use crate::Result;

pub(super) struct Names<'a> {
    labels: BTreeMap<&'a [u8], bool>,
    locations: BTreeMap<(u32, u32), Vec<&'a [u8]>>,
    globals: BTreeSet<u16>,
    /// Static declarations by script and slot; false when declared twice.
    statics: BTreeMap<(u32, u16), bool>,
    /// Declaring script of each folder slot; None when declared twice.
    folders: BTreeMap<(Folder<'a>, u16), Option<u32>>,
    script_folders: BTreeMap<u32, &'a [u8]>,
}

/// A script without a YSTL entry is a folder of its own.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Folder<'a> {
    Path(&'a [u8]),
    Script(u32),
}

impl<'a> Names<'a> {
    pub(super) fn new(
        labels: Option<&'a Labels<'a>>,
        variables: Option<&Variables<'_>>,
        index: Option<&'a ScriptIndex<'a>>,
    ) -> Self {
        let mut names = Self {
            labels: BTreeMap::new(),
            locations: BTreeMap::new(),
            globals: BTreeSet::new(),
            statics: BTreeMap::new(),
            folders: BTreeMap::new(),
            script_folders: BTreeMap::new(),
        };
        if let Some(index) = index {
            for entry in &index.scripts {
                names.script_folders.insert(entry.id, entry.folder());
            }
        }
        if let Some(labels) = labels {
            for label in &labels.labels {
                names
                    .labels
                    .entry(label.name)
                    .and_modify(|unique| *unique = false)
                    .or_insert(true);
                names
                    .locations
                    .entry((u32::from(label.script_id), label.instruction))
                    .or_default()
                    .push(label.name);
            }
        }
        if let Some(variables) = variables {
            for variable in &variables.variables {
                if matches!(variable.initial, VariableInitial::Unused) {
                    continue;
                }
                let script = u32::from(variable.script_id);
                match variable.scope {
                    VariableScope::Global => {
                        names.globals.insert(variable.slot);
                    }
                    VariableScope::Static => {
                        names
                            .statics
                            .entry((script, variable.slot))
                            .and_modify(|unique| *unique = false)
                            .or_insert(true);
                    }
                    VariableScope::Folder => {
                        let folder = names.folder(script);
                        names
                            .folders
                            .entry((folder, variable.slot))
                            .and_modify(|owner| *owner = None)
                            .or_insert(Some(script));
                    }
                }
            }
        }
        names
    }

    fn folder(&self, script: u32) -> Folder<'a> {
        self.script_folders
            .get(&script)
            .map_or(Folder::Script(script), |&path| Folder::Path(path))
    }

    fn at(&self, script: u32, instruction: u32) -> &[&'a [u8]] {
        self.locations
            .get(&(script, instruction))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn variable(&self, script: u32, slot: u16) -> String {
        let folder = match self.folder(script) {
            Folder::Path(path) => {
                let mut matches = ScriptIndexEntry::folders(path)
                    .filter_map(|folder| self.folders.get(&(Folder::Path(folder), slot)));
                let first = matches.next();
                if matches.next().is_some() {
                    Some(&None)
                } else {
                    first
                }
            }
            own => self.folders.get(&(own, slot)),
        };
        match (
            self.globals.contains(&slot),
            self.statics.get(&(script, slot)),
            folder,
        ) {
            (true, None, None) => format!("global[{slot}]"),
            (false, Some(true), None) => format!("static[{script}:{slot}]"),
            (false, None, Some(Some(owner))) => format!("folder[{owner}:{slot}]"),
            _ => format!("slot[{slot}]"),
        }
    }
}

pub(super) fn write_script(
    out: &mut impl Write,
    name: &str,
    id: u32,
    script: &Script,
    commands: &Commands<'_>,
    names: &Names<'_>,
) -> Result<()> {
    for instruction in script.instructions() {
        let command = commands
            .get(instruction.opcode)
            .ok_or("missing YSCM command")?;
        let mnemonic = SHIFT_JIS.decode_without_bom_handling(command.name).0;
        write!(
            out,
            "{name}\t0x{:08x}\t{}\t{}",
            instruction.offset,
            instruction.line,
            mnemonic.escape_debug()
        )?;
        let labels = names.at(id, script.instruction_address(instruction));
        if !labels.is_empty() {
            write!(out, "\tlabels=")?;
            write_labels(out, labels)?;
        }
        if instruction.extra != 0 {
            write!(out, "\textra=0x{:04x}", instruction.extra)?;
        }
        for argument in script.arguments(instruction) {
            let definition = command
                .arguments
                .get(usize::from(argument.id))
                .filter(|arg| !arg.name.is_empty());
            if let Some(definition) = definition {
                let name = SHIFT_JIS.decode_without_bom_handling(definition.name).0;
                write!(out, "\t{}", name.escape_debug())?;
            } else {
                write!(out, "\targ{}", argument.id)?;
            }
            if argument.assignment != 0 {
                write!(out, "[assign={}]", argument.assignment)?;
            }
            write!(out, "=")?;
            let label_operand = matches!(command.name, b"GO" | b"GOSUB") && argument.id == 0;
            write_argument(out, script, id, argument, label_operand, names)?;
        }
        writeln!(out)?;
    }
    Ok(())
}

fn write_argument(
    out: &mut impl Write,
    script: &Script,
    id: u32,
    argument: &Argument,
    label_operand: bool,
    names: &Names<'_>,
) -> Result<()> {
    match argument.kind {
        ArgumentKind::Text => {
            let bytes = script
                .argument_bytes(argument)
                .ok_or("invalid WORD resource")?;
            write!(out, "{}", quoted(bytes))?;
        }
        ArgumentKind::Expression => {
            let bytes = script
                .argument_bytes(argument)
                .ok_or("invalid expression resource")?;
            let expression = format_expression(bytes, id, label_operand, names)?;
            write!(out, "{expression}")?;
        }
        ArgumentKind::Branch => match argument.branch_target() {
            Some(target) => {
                let labels = names.at(id, target);
                if !labels.is_empty() {
                    write_labels(out, labels)?;
                }
                write!(
                    out,
                    "@0x{:08x}(resource=0x{:x})",
                    script.branch_byte_offset(target),
                    argument.offset
                )?;
            }
            None => write!(out, "none(resource=0x{:x})", argument.offset)?,
        },
        ArgumentKind::Descriptor => {
            write!(
                out,
                "descriptor(size=0x{:x},offset=0x{:x})",
                argument.size, argument.offset
            )?;
        }
    }
    Ok(())
}

fn format_expression(
    bytes: &[u8],
    id: u32,
    label_operand: bool,
    names: &Names<'_>,
) -> Result<String> {
    if label_operand {
        let mut tokens = Expression::new(bytes);
        if let (Some(Ok(Token::String { bytes, delimiter })), None) = (tokens.next(), tokens.next())
            && names.labels.get(bytes) == Some(&true)
        {
            return Ok(format!(
                "label({})",
                quoted_with(bytes, char::from(delimiter))
            ));
        }
    }
    let mut text = String::from("[");
    let mut separator = "";
    for token in Expression::new(bytes) {
        let Ok(token) = token else {
            return Ok(format!("raw({})", Hex(bytes)));
        };
        text.push_str(separator);
        match token {
            Token::Integer(value) => write!(text, "{value}")?,
            Token::Float(value) => write!(text, "{value:?}")?,
            Token::String { bytes, delimiter } => {
                text.push_str(&quoted_with(bytes, char::from(delimiter)))
            }
            Token::Operator(value) => text.push_str(value),
            Token::Variable { form, prefix, slot } => {
                let variable = names.variable(id, slot);
                let marker = char::from(prefix);
                let reference = if marker.is_ascii_graphic() {
                    format!("{marker}{variable}")
                } else {
                    format!("0x{prefix:02x}:{variable}")
                };
                match form {
                    VariableForm::Scalar => text.push_str(&reference),
                    VariableForm::IndexBase => write!(text, "base({reference})")?,
                    VariableForm::Array => write!(text, "array({reference})")?,
                }
            }
            Token::Raw { opcode, payload } => write!(text, "op0x{opcode:02x}({})", Hex(payload))?,
        }
        separator = " ";
    }
    text.push(']');
    Ok(text)
}

fn write_labels(out: &mut impl Write, labels: &[&[u8]]) -> std::io::Result<()> {
    write!(out, "[")?;
    for (index, &label) in labels.iter().enumerate() {
        if index != 0 {
            write!(out, ",")?;
        }
        write!(out, "{}", quoted(label))?;
    }
    write!(out, "]")
}

pub(super) fn quoted(bytes: &[u8]) -> String {
    quoted_with(bytes, '"')
}

fn quoted_with(bytes: &[u8], delimiter: char) -> String {
    let (text, had_errors) = SHIFT_JIS.decode_without_bom_handling(bytes);
    if had_errors {
        return format!("sjis({})", Hex(bytes));
    }
    let mut quoted = String::new();
    quoted.push(delimiter);
    quoted.extend(text.chars().flat_map(char::escape_debug));
    quoted.push(delimiter);
    quoted
}

struct Hex<'a>(&'a [u8]);

impl fmt::Display for Hex<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}
