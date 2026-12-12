//! `yuris`: command-line tools for YU-RIS game files.

use std::collections::BTreeMap;
use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use encoding_rs::SHIFT_JIS;
use yuris_core::ypf::{Archive, Entry};

mod run;
mod ybn;

const USAGE: &str = "\
usage: yuris ypf list <archive.ypf>
       yuris ypf extract <archive.ypf> <out-dir> [--name <entry>]
       yuris ybn info <file>
       yuris ybn disasm <ysbin-dir-or-ypf> [--script <name>]
       yuris run <game-data-dir> [--choices 1,2,1 | --scan] [--max-lines N] [--idle-limit N] [--trace]
       yuris play <game-data-dir> [--mute] [--save-engine original-engine.exe]
                  [--font-substitute requested=installed]
       yuris oracle <game-data-dir> --script <ticks.tsv> --environment <windows.tsv> --manifest <checkpoint.tsv> --out <new-dir> --seed N --visit N [--config <snapshot.sd>] [--window-states <flags.tsv>] [--window-activity <activity.tsv>] [--trace-input] [--capture-rounds <rounds.txt>] [--complete-checkpoint-round] [--save-engine original-engine.exe]
                  Windows --save-engine requires YURIS_SAVE_DIR.
                  Completed checkpoints add same-round pixels; the next visit must follow the drained round.
       yuris render <game-data-dir> [--choices 1,2,1] --at title|line:N|frame:N --out <file.png> [--sound <file.wav>]
                    [--font-substitute requested=installed]";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [help] | [_, help]
            if help == "--help"
                && (args.len() == 1
                    || args[0] == "ypf"
                    || args[0] == "ybn"
                    || args[0] == "run"
                    || args[0] == "render"
                    || args[0] == "play"
                    || args[0] == "oracle") =>
        {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        [ypf, list_cmd, input] if ypf == "ypf" && list_cmd == "list" => list(Path::new(input)),
        [ypf, extract_cmd, input, output] if ypf == "ypf" && extract_cmd == "extract" => {
            extract(Path::new(input), Path::new(output), None)
        }
        [ypf, extract_cmd, input, output, flag, name]
            if ypf == "ypf" && extract_cmd == "extract" && flag == "--name" =>
        {
            extract(Path::new(input), Path::new(output), Some(name))
        }
        [group, command, input] if group == "ybn" && command == "info" => {
            ybn::info(Path::new(input))
        }
        [group, command, input] if group == "ybn" && command == "disasm" => {
            ybn::disassemble(Path::new(input), None)
        }
        [group, command, input, flag, name]
            if group == "ybn" && command == "disasm" && flag == "--script" =>
        {
            ybn::disassemble(Path::new(input), Some(name))
        }
        [command, game_dir, options @ ..] if command == "run" => {
            run::preview(Path::new(game_dir), options)
        }
        [command, game_dir, options @ ..] if command == "render" => {
            run::render::render(Path::new(game_dir), options)
        }
        [command, game_dir, options @ ..] if command == "play" => {
            run::play_game(Path::new(game_dir), options)
        }
        [command, game_dir, options @ ..] if command == "oracle" => {
            run::oracle::run(Path::new(game_dir), options)
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("yuris: {error}");
            ExitCode::FAILURE
        }
    }
}

fn open_archive(path: &Path) -> Result<Archive<File>> {
    let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Archive::open(file).map_err(|error| format!("{}: {error}", path.display()).into())
}

fn list(path: &Path) -> Result<()> {
    let archive = open_archive(path)?;
    let mut out = BufWriter::new(io::stdout().lock());
    for entry in archive.entries() {
        let (name, _) = SHIFT_JIS.decode_without_bom_handling(entry.raw_name());
        for character in name.chars() {
            if character.is_control() {
                write!(out, "{}", character.escape_default())?;
            } else {
                write!(out, "{character}")?;
            }
        }
        writeln!(
            out,
            "\t{}\t{}\t{}\t{}\t{:08x}\t{:08x}",
            entry.packed_size,
            entry.unpacked_size,
            entry.compressed,
            entry.offset,
            entry.name_checksum,
            entry.checksum,
        )?;
    }
    out.flush()?;
    Ok(())
}

fn extract(input: &Path, output: &Path, selection: Option<&OsStr>) -> Result<()> {
    let mut archive = open_archive(input)?;
    let entries = archive.entries();
    let files = if let Some(selection) = selection {
        let label = selection.to_str().ok_or("--name must be Unicode")?;
        let (name, _, had_errors) = SHIFT_JIS.encode(label);
        if had_errors {
            return Err("--name cannot be encoded as Shift-JIS".into());
        }
        let mut matches = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.raw_name() == name.as_ref());
        let (index, entry) = matches
            .next()
            .ok_or_else(|| format!("no entry named {label:?}"))?;
        if matches.next().is_some() {
            return Err(format!("more than one entry named {label:?}").into());
        }
        vec![(index, output_path(entry)?)]
    } else {
        entries
            .iter()
            .enumerate()
            .map(|(index, entry)| Ok((index, output_path(entry)?)))
            .collect::<Result<Vec<_>>>()?
    };

    check_output_paths(&files)?;
    fs::create_dir_all(output)?;
    let root = output.canonicalize()?;
    for (index, path) in files {
        create_output_parents(&root, &path)?;
        let destination = root.join(path);
        let mut file = File::create_new(&destination)
            .map_err(|error| format!("{}: {error}", destination.display()))?;
        if let Err(error) = archive.write_entry(index, &mut file) {
            drop(file);
            let message = format!("{}: {error}", destination.display());
            return match fs::remove_file(&destination) {
                Ok(()) => Err(message.into()),
                Err(cleanup) => {
                    Err(format!("{message} (cannot remove the partial file: {cleanup})").into())
                }
            };
        }
    }
    Ok(())
}

fn check_output_paths(files: &[(usize, PathBuf)]) -> Result<()> {
    let mut paths = BTreeMap::new();
    for (_, path) in files {
        let mut key = PathBuf::new();
        let mut components = path.iter().peekable();
        while let Some(component) = components.next() {
            key.push(component.to_string_lossy().to_uppercase());
            let directory = components.peek().is_some();
            if paths
                .insert(key.clone(), directory)
                .is_some_and(|previous| !previous || !directory)
            {
                return Err(format!("output path collision at {}", path.display()).into());
            }
        }
    }
    Ok(())
}

fn output_path(entry: &Entry) -> Result<PathBuf> {
    let name = SHIFT_JIS
        .decode_without_bom_handling_and_without_replacement(entry.raw_name())
        .ok_or_else(|| {
            format!(
                "cannot decode entry name {:?}",
                entry.raw_name().escape_ascii()
            )
        })?;
    let mut path = PathBuf::new();
    for component in name.split(['/', '\\']) {
        if component.is_empty()
            || component.ends_with(['.', ' '])
            || component
                .chars()
                .any(|c| c.is_control() || "<>:\"|?*".contains(c))
            || is_device_name(component)
        {
            return Err(format!("unsafe entry path {name:?}").into());
        }
        path.push(component);
    }
    Ok(path)
}

fn is_device_name(component: &str) -> bool {
    let (stem, _) = component.split_once('.').unwrap_or((component, ""));
    let stem = stem.trim_end_matches(' ').to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn create_output_parents(root: &Path, path: &Path) -> Result<()> {
    let mut current = root.to_owned();
    if let Some(parent) = path.parent() {
        for component in parent.components() {
            current.push(component);
            match fs::create_dir(&current) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    if !is_plain_directory(&fs::symlink_metadata(&current)?) {
                        return Err(format!("unsafe output directory {}", current.display()).into());
                    }
                }
                Err(error) => return Err(format!("{}: {error}", current.display()).into()),
            }
        }
    }
    Ok(())
}

fn is_plain_directory(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    metadata.file_type().is_dir()
}
