use std::collections::{BTreeMap, btree_map::Entry};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use yuris_core::{
    ybn::{Commands, Script, ScriptHeader},
    ypf::Archive,
};

use crate::{Result, open_archive};

pub(crate) const COMMANDS: &str = "ysc.ybn";
pub(crate) const LABELS: &str = "ysl.ybn";
pub(crate) const VARIABLES: &str = "ysv.ybn";
pub(crate) const CONFIG: &str = "yscfg.ybn";
pub(crate) const INDEX: &str = "yst_list.ybn";

pub(crate) enum Source {
    Loose(BTreeMap<String, PathBuf>),
    Packed(Archive<File>, BTreeMap<String, usize>),
}

impl Source {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        if path.is_dir() {
            let mut files = BTreeMap::new();
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                if !entry.file_type()?.is_file() {
                    continue;
                }
                let name = entry.file_name();
                if let Some(name) = name.to_str().and_then(member_name) {
                    insert(&mut files, name, entry.path())?;
                }
            }
            Ok(Self::Loose(files))
        } else {
            let archive = open_archive(path)?;
            let mut files = BTreeMap::new();
            for (index, entry) in archive.entries().iter().enumerate() {
                if let Some(name) = packed_name(entry.raw_name()) {
                    insert(&mut files, name, index)?;
                }
            }
            Ok(Self::Packed(archive, files))
        }
    }

    pub(crate) fn scripts(&self) -> Vec<String> {
        fn names<T>(files: &BTreeMap<String, T>) -> Vec<String> {
            files
                .keys()
                .filter(|name| script_id(name).is_some())
                .cloned()
                .collect()
        }
        match self {
            Self::Loose(files) => names(files),
            Self::Packed(_, files) => names(files),
        }
    }

    pub(crate) fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        match self {
            Self::Loose(files) => files
                .get(name)
                .map(|path| {
                    fs::read(path).map_err(|error| format!("{}: {error}", path.display()).into())
                })
                .transpose(),
            Self::Packed(archive, files) => files
                .get(name)
                .map(|&index| {
                    let mut bytes = Bytes(Vec::new());
                    archive
                        .write_entry(index, &mut bytes)
                        .map_err(|error| format!("{name}: {error}"))?;
                    Ok(bytes.0)
                })
                .transpose(),
        }
    }

    pub(crate) fn required(&mut self, name: &str) -> Result<Vec<u8>> {
        self.read(name)?
            .ok_or_else(|| format!("missing YBN member {name}").into())
    }

    pub(crate) fn script(
        &mut self,
        name: &str,
        siblings: &[String],
        commands: &Commands<'_>,
        sibling_keys: &mut BTreeMap<u32, u32>,
    ) -> Result<Script> {
        let bytes = self.required(name)?;
        let header = ScriptHeader::read(&bytes).map_err(|error| format!("{name}: {error}"))?;
        let needs_key = header.instruction_bytes != 0 || header.resource_bytes != 0;
        let key = if header.argument_bytes == 0 && needs_key {
            Some(match sibling_keys.entry(header.version) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    *entry.insert(self.sibling_key(siblings, header.version, commands)?)
                }
            })
        } else {
            None
        };
        Script::read(bytes, commands, key).map_err(|error| format!("{name}: {error}").into())
    }

    fn sibling_key(
        &mut self,
        scripts: &[String],
        version: u32,
        commands: &Commands<'_>,
    ) -> Result<u32> {
        let mut key = None;
        for script in scripts {
            let bytes = self.required(script)?;
            let header =
                ScriptHeader::read(&bytes).map_err(|error| format!("{script}: {error}"))?;
            if header.version != version {
                continue;
            }
            let candidate = if header.is_inline() {
                match Script::read(bytes, commands, None) {
                    Ok(parsed) => parsed.key,
                    Err(error @ yuris_core::ybn::Error::Allocation(_)) => return Err(error.into()),
                    Err(_) => None,
                }
            } else {
                ScriptHeader::derive_key(&bytes).map_err(|error| format!("{script}: {error}"))?
            };
            if let Some(candidate) = candidate {
                if key.is_some_and(|key| key != candidate) {
                    return Err("companion scripts use different XOR keys".into());
                }
                key = Some(candidate);
            }
        }
        key.ok_or_else(|| yuris_core::ybn::Error::MissingKey.into())
    }
}

fn insert<T>(files: &mut BTreeMap<String, T>, name: String, value: T) -> Result<()> {
    if files.insert(name.clone(), value).is_some() {
        return Err(format!("more than one YBN member named {name}").into());
    }
    Ok(())
}

pub(crate) fn script_id(name: &str) -> Option<u32> {
    let digits = name.strip_prefix("yst")?.strip_suffix(".ybn")?;
    if digits.len() == 5 && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        digits.parse().ok()
    } else {
        None
    }
}

fn member_name(name: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    (matches!(
        name.as_str(),
        COMMANDS | LABELS | VARIABLES | INDEX | CONFIG
    ) || script_id(&name).is_some())
    .then_some(name)
}

fn packed_name(bytes: &[u8]) -> Option<String> {
    let mut parts = bytes.split(|byte| matches!(byte, b'/' | b'\\'));
    let first = parts.next()?;
    let bare = if let Some(second) = parts.next() {
        if !first.eq_ignore_ascii_case(b"ysbin") || parts.next().is_some() {
            return None;
        }
        second
    } else {
        first
    };
    member_name(std::str::from_utf8(bare).ok()?)
}

// Grow only as data is decoded, using a fallible allocation for archive members.
struct Bytes(Vec<u8>);

impl Write for Bytes {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.try_reserve(data.len()).map_err(io::Error::other)?;
        self.0.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
