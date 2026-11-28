use std::collections::{BTreeMap, btree_map::Entry};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use yuris_core::ybn::{
    Commands, Config, ErrorMessages, GlobalCounts, Header, Kind, Labels, Script, ScriptHeader,
    ScriptIndex, Variables, supports_version,
};

use self::render::{Names, quoted, write_script};
use self::source::{COMMANDS, INDEX, LABELS, Source, VARIABLES, script_id};
use crate::Result;

mod render;
mod source;

pub(super) fn info(path: &Path) -> Result<()> {
    let context = |error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
    let bytes = fs::read(path).map_err(|error| context(&error))?;
    let header = Header::read(&bytes).map_err(|error| context(&error))?;
    if !supports_version(header.version) {
        let error = yuris_core::ybn::Error::UnsupportedVersion(header.version);
        return Err(context(&error).into());
    }
    let mut out = BufWriter::new(io::stdout().lock());
    writeln!(
        out,
        "format\t{}\nversion\t{}\nfile_bytes\t{}",
        header.kind.magic(),
        header.version,
        bytes.len()
    )?;
    write_details(&mut out, header.kind, &bytes).map_err(|error| context(&*error))?;
    out.flush()?;
    Ok(())
}

fn write_details(out: &mut impl Write, kind: Kind, bytes: &[u8]) -> Result<()> {
    match kind {
        Kind::Script => {
            let script = ScriptHeader::read(bytes)?;
            if let Some(count) = script.instruction_count {
                writeln!(out, "instructions\t{count}")?;
            } else {
                writeln!(out, "instructions\tinterleaved records")?;
            }
            writeln!(out, "instruction_bytes\t{}", script.instruction_bytes)?;
            writeln!(out, "argument_bytes\t{}", script.argument_bytes)?;
            writeln!(out, "resource_bytes\t{}", script.resource_bytes)?;
            writeln!(out, "resource_offset\t{}", script.resource_offset())?;
            writeln!(out, "line_bytes\t{}", script.line_bytes)?;
            writeln!(out, "reserved\t0x{:08x}", script.reserved)?;
            match ScriptHeader::derive_key(bytes)? {
                Some(key) => writeln!(
                    out,
                    "xor_key\t0x{key:08x}\nkey_source\tfirst resource offset"
                )?,
                None if script.is_inline() => writeln!(out, "xor_key\trequires the command table")?,
                None => writeln!(out, "xor_key\tunavailable from this file")?,
            }
        }
        Kind::Commands => {
            let table = Commands::read(bytes)?;
            writeln!(
                out,
                "commands\t{}\nreserved\t0x{:08x}\ntrailing_bytes\t{}",
                table.commands.len(),
                table.reserved,
                table.trailing.len()
            )?;
        }
        Kind::Labels => {
            let table = Labels::read(bytes)?;
            writeln!(out, "labels\t{}", table.labels.len())?;
        }
        Kind::Variables => {
            let table = Variables::read(bytes)?;
            writeln!(out, "variables\t{}", table.variables.len())?;
        }
        Kind::Errors => {
            let table = ErrorMessages::read(bytes)?;
            writeln!(
                out,
                "messages\t{}\nreserved\t0x{:08x}",
                table.messages.len(),
                table.reserved
            )?;
        }
        Kind::Counts => {
            let counts = GlobalCounts::read(bytes)?;
            writeln!(
                out,
                "variables\t{}\ntexts\t{}",
                counts.variables, counts.texts
            )?;
        }
        Kind::Config => {
            let config = Config::read(bytes)?;
            writeln!(
                out,
                "width\t{}\nheight\t{}\ncaption\t{}\ntrailing_bytes\t{}",
                config.width,
                config.height,
                quoted(config.caption),
                config.trailing.len()
            )?;
        }
        Kind::Index => {
            let index = ScriptIndex::read(bytes)?;
            writeln!(out, "script_slots\t{}", index.scripts.len())?;
        }
    }
    Ok(())
}

pub(super) fn disassemble(path: &Path, selected: Option<&OsStr>) -> Result<()> {
    let mut source = Source::open(path)?;
    let scripts = source.scripts();
    let selection = match selected {
        Some(name) => {
            let name = name
                .to_str()
                .ok_or("--script must be a script filename")?
                .to_ascii_lowercase();
            if !scripts.contains(&name) {
                return Err(format!("no YBN script named {name:?}").into());
            }
            Some(name)
        }
        None => None,
    };
    if scripts.is_empty() {
        return Err("input contains no YSTB scripts".into());
    }
    let commands = source.required(COMMANDS)?;
    let commands = Commands::read(&commands).map_err(|error| format!("{COMMANDS}: {error}"))?;
    let label_bytes = source.read(LABELS)?;
    let variables_bytes = source.read(VARIABLES)?;
    let labels = label_bytes
        .as_deref()
        .map(Labels::read)
        .transpose()
        .map_err(|error| format!("{LABELS}: {error}"))?;
    let variables = variables_bytes
        .as_deref()
        .map(Variables::read)
        .transpose()
        .map_err(|error| format!("{VARIABLES}: {error}"))?;
    let index_bytes = source.read(INDEX)?;
    let index = index_bytes
        .as_deref()
        .map(ScriptIndex::read)
        .transpose()
        .map_err(|error| format!("{INDEX}: {error}"))?;
    let names = Names::new(labels.as_ref(), variables.as_ref(), index.as_ref());

    let mut sibling_keys = BTreeMap::new();
    let mut out = BufWriter::new(io::stdout().lock());
    for name in scripts
        .iter()
        .filter(|&name| selection.as_ref().is_none_or(|selected| name == selected))
    {
        let bytes = source.required(name)?;
        let header = ScriptHeader::read(&bytes).map_err(|error| format!("{name}: {error}"))?;
        let needs_key = header.instruction_bytes != 0 || header.resource_bytes != 0;
        let explicit_key = if header.argument_bytes == 0 && needs_key {
            let key = match sibling_keys.entry(header.version) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    *entry.insert(source.sibling_key(&scripts, header.version, &commands)?)
                }
            };
            Some(key)
        } else {
            None
        };
        let script = Script::read(bytes, &commands, explicit_key)
            .map_err(|error| format!("{name}: {error}"))?;
        let id = script_id(name).ok_or("invalid YSTB filename")?;
        write_script(&mut out, name, id, &script, &commands, &names)?;
    }
    out.flush()?;
    Ok(())
}
