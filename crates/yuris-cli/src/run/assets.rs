use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use encoding_rs::SHIFT_JIS;
use yuris_core::ypf::Archive;
use yuris_host::{Bitmap, MAX_FILE_BYTES, decode_asset, image_extension};

const MAX_ARCHIVES: usize = 128;
const MAX_MEMBERS: usize = 250_000;
const MAX_DIRECTORY_FILES: usize = 1024;

pub(super) struct ResourceData {
    pub(super) bytes: Vec<u8>,
    pub(super) archive_type: Option<u8>,
}

#[derive(Clone, Copy)]
struct ResourceMember {
    archive: usize,
    index: usize,
    update: u8,
    base_count: u8,
    duplicate: bool,
}

pub(super) struct Assets {
    root: PathBuf,
    packs: Vec<Archive<File>>,
    members: BTreeMap<String, (usize, usize)>,
    resource_members: BTreeMap<String, ResourceMember>,
    indexed: bool,
    behaviors: Cell<Option<super::product::Behaviors>>,
}

impl Assets {
    pub(super) fn new(root: &Path) -> io::Result<Self> {
        Ok(Self {
            root: root.canonicalize()?,
            packs: Vec::new(),
            members: BTreeMap::new(),
            resource_members: BTreeMap::new(),
            indexed: false,
            behaviors: Cell::new(None),
        })
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    pub(super) fn engine_behaviors(&self, version: u32) -> io::Result<super::product::Behaviors> {
        if let Some(behaviors) = self.behaviors.get() {
            return Ok(behaviors);
        }
        let behaviors = super::product::read(&self.root, version)?;
        self.behaviors.set(Some(behaviors));
        Ok(behaviors)
    }

    /// What `engine_behaviors` found, once it has run.
    pub(super) fn known_behaviors(&self) -> Option<super::product::Behaviors> {
        self.behaviors.get()
    }

    /// Resolve native FILE bytes once, using the shared sound path rules and
    /// loose-file lookup. Movie sources never fall through to YPF members.
    pub(super) fn loose_native_file(
        &self,
        raw: &[u8],
    ) -> io::Result<Option<yuris_core::vm::MovieFile>> {
        let canonical = canonical_name(raw)?;
        if canonical.is_empty() {
            return Ok(None);
        }
        let decoded = SHIFT_JIS
            .decode_without_bom_handling_and_without_replacement(&canonical)
            .ok_or_else(|| invalid("invalid native resource path"))?;
        let Some(path) = self.resource_loose_path(decoded.as_ref())? else {
            return Ok(None);
        };
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound
                        | io::ErrorKind::PermissionDenied
                        | io::ErrorKind::IsADirectory
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        if !file.metadata()?.is_file() {
            return Ok(None);
        }
        Ok(Some(yuris_core::vm::MovieFile {
            name: native_name(&canonical),
            path,
        }))
    }

    fn index(&mut self) -> io::Result<()> {
        if self.indexed {
            return Ok(());
        }
        let pac = self.root.join("pac").canonicalize()?;
        if !pac.starts_with(&self.root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "pac is outside the game directory",
            ));
        }
        let mut paths = Vec::new();
        for item in fs::read_dir(pac)? {
            let item = item?;
            let path = item.path();
            if item.file_type()?.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("ypf"))
            {
                if paths.len() == MAX_ARCHIVES {
                    return Err(invalid("too many game archives"));
                }
                paths.push(path);
            }
        }
        paths.sort_unstable();
        for path in paths {
            let update = resource_update(&path);
            let mut file = File::open(path)?;
            let mut magic = [0; 4];
            if file.read(&mut magic)? != 4 || &magic != b"YPF\0" {
                continue;
            }
            // The VM only addresses archives that use a supported, readable YPF index.
            let Ok(archive) = Archive::open(file) else {
                continue;
            };
            if self.members.len().saturating_add(archive.entries().len()) > MAX_MEMBERS {
                return Err(invalid("too many game archive entries"));
            }
            for (index, member) in archive.entries().iter().enumerate() {
                if let Some(name) = name(member.raw_name()) {
                    let key = name.to_ascii_lowercase();
                    self.members
                        .entry(key.clone())
                        .or_insert((self.packs.len(), index));
                    self.resource_members
                        .entry(key)
                        .and_modify(|member| {
                            member.duplicate = true;
                            member.base_count =
                                member.base_count.saturating_add(u8::from(update == 0));
                            if update != 0 && update >= member.update {
                                member.archive = self.packs.len();
                                member.index = index;
                                member.update = update;
                            }
                        })
                        .or_insert(ResourceMember {
                            archive: self.packs.len(),
                            index,
                            update,
                            base_count: u8::from(update == 0),
                            duplicate: false,
                        });
                }
            }
            self.packs.push(archive);
        }
        self.indexed = true;
        Ok(())
    }

    fn loose(&self, path: &str) -> Option<PathBuf> {
        inside(&self.root, Path::new(path))
    }

    pub(super) fn size(&mut self, raw: &[u8], folder: bool) -> io::Result<Option<u64>> {
        let Some(path) = name(raw) else {
            return Ok(None);
        };
        if let Some(metadata) = self.loose(&path).and_then(|path| path.metadata().ok())
            && (folder && metadata.is_dir() || !folder && metadata.is_file())
        {
            return Ok(Some(metadata.len()));
        }
        self.index()?;
        let key = path.to_ascii_lowercase();
        if folder {
            let prefix = key + "/";
            return Ok(self
                .members
                .range(prefix.clone()..)
                .next()
                .filter(|(name, _)| name.starts_with(&prefix))
                .map(|_| 0));
        }
        let entry = self.members.get(&key).or_else(|| {
            if Path::new(&key).extension().is_some() {
                return None;
            }
            let prefix = key + ".";
            self.members
                .range(prefix.clone()..)
                .next()
                .filter(|(name, _)| {
                    name.strip_prefix(&prefix)
                        .is_some_and(|suffix| !suffix.contains('/'))
                })
                .map(|(_, entry)| entry)
        });
        Ok(entry
            .map(|&(archive, index)| u64::from(self.packs[archive].entries()[index].unpacked_size)))
    }

    pub(super) fn read(&mut self, raw: &[u8], limit: usize) -> io::Result<Vec<u8>> {
        let path = name(raw).ok_or_else(|| invalid("invalid game asset path"))?;
        if let Some(path) = self.loose(&path)
            && path.is_file()
        {
            let mut file = File::open(path)?;
            if file.metadata()?.len() > limit as u64 {
                return Err(invalid("game asset exceeds the byte limit"));
            }
            let mut bytes = Vec::new();
            file.by_ref()
                .take(limit as u64 + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() > limit {
                return Err(invalid("game asset exceeds the byte limit"));
            }
            return Ok(bytes);
        }
        self.index()?;
        let &(archive, index) = self
            .members
            .get(&path.to_ascii_lowercase())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("game asset {path:?}"))
            })?;
        let archive = &mut self.packs[archive];
        let bytes = archive.entries()[index].unpacked_size as usize;
        if bytes > limit {
            return Err(invalid("game asset exceeds the byte limit"));
        }
        let mut data = Vec::new();
        data.try_reserve_exact(bytes).map_err(io::Error::other)?;
        archive
            .write_entry(index, &mut data)
            .map_err(io::Error::other)?;
        Ok(data)
    }

    // Shared native FILE lookup for SOUND and YMV. This only indexes/reads
    // resources; it never decodes audio, records playback, or opens a device.
    pub(super) fn read_native_resource(
        &mut self,
        raw: &[u8],
        limit: usize,
        version: u32,
        pack_first: bool,
    ) -> io::Result<ResourceData> {
        let path = name(raw).ok_or_else(|| invalid("invalid native resource path"))?;
        // Registered native resource tables, memory caches and embedded EXE
        // sources have no registration path in this filesystem host.
        if pack_first && let Some(data) = self.resource_pack(&path, limit, version)? {
            return Ok(data);
        }
        if let Some(path) = self.resource_loose_path(&path)?
            && path.is_file()
        {
            let mut file = File::open(path)?;
            if file.metadata()?.len() > limit as u64 {
                return Err(invalid("native resource exceeds the byte limit"));
            }
            let mut bytes = Vec::new();
            file.by_ref()
                .take(limit as u64 + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() > limit {
                return Err(invalid("native resource exceeds the byte limit"));
            }
            return Ok(ResourceData {
                bytes,
                archive_type: None,
            });
        }
        if !pack_first && let Some(data) = self.resource_pack(&path, limit, version)? {
            return Ok(data);
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "native resource was not found",
        ))
    }

    fn resource_pack(
        &mut self,
        path: &str,
        limit: usize,
        version: u32,
    ) -> io::Result<Option<ResourceData>> {
        if !self.indexed && !self.root.join("pac").try_exists()? {
            return Ok(None);
        }
        self.index()?;
        let Some(member) = self
            .resource_members
            .get(&path.to_ascii_lowercase())
            .copied()
        else {
            return Ok(None);
        };
        if version == 247 && member.duplicate || member.base_count > 1 {
            return Err(invalid(
                "duplicate native resource member in ordinary archives",
            ));
        }
        let archive = &mut self.packs[member.archive];
        let entry = &archive.entries()[member.index];
        let archive_type = Some(entry.file_type);
        let length = entry.unpacked_size as usize;
        if length > limit {
            return Err(invalid("native resource exceeds the byte limit"));
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(length).map_err(io::Error::other)?;
        archive
            .write_entry(member.index, &mut bytes)
            .map_err(io::Error::other)?;
        Ok(Some(ResourceData {
            bytes,
            archive_type,
        }))
    }

    fn resource_loose_path(&self, path: &str) -> io::Result<Option<PathBuf>> {
        match self.root.join(path).canonicalize() {
            Ok(path) if path.starts_with(&self.root) => return Ok(Some(path)),
            Ok(_) => return Err(invalid("native resource is outside the game directory")),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound
                        | io::ErrorKind::NotADirectory
                        | io::ErrorKind::InvalidFilename
                ) => {}
            Err(error) => return Err(error),
        }
        // Match Win32's ASCII case-insensitive lookup on other hosts too.
        let mut current = self.root.clone();
        for part in path.split('/') {
            let mut found = None;
            let entries = match fs::read_dir(&current) {
                Ok(entries) => entries,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound
                            | io::ErrorKind::NotADirectory
                            | io::ErrorKind::InvalidFilename
                    ) =>
                {
                    return Ok(None);
                }
                Err(error) => return Err(error),
            };
            for entry in entries {
                let entry = entry?;
                if entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case(part))
                {
                    if found.is_some() {
                        return Err(invalid("ambiguous native resource path"));
                    }
                    found = Some(entry.path());
                }
            }
            let Some(path) = found else {
                return Ok(None);
            };
            current = path.canonicalize()?;
            if !current.starts_with(&self.root) {
                return Err(invalid("native resource is outside the game directory"));
            }
        }
        Ok(Some(current))
    }

    pub(super) fn image(&mut self, raw: &[u8], version: u32) -> io::Result<Bitmap> {
        let path = name(raw).ok_or_else(|| invalid("invalid image asset path"))?;
        // CG documents this extension order. The WebP extension is used by
        // the newer YPF 500 game even though its script omits the extension.
        if Path::new(&path).extension().is_none() || !image_extension(Path::new(&path)) {
            for ext in [
                b".png".as_slice(),
                b".bmp",
                b".jpg",
                b".gif",
                b".webp",
                b".jpeg",
            ] {
                let candidate = [raw, ext].concat();
                match self.read(&candidate, MAX_FILE_BYTES) {
                    Ok(data) => return decode_asset(&data, version),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                    Err(error) => return Err(error),
                }
            }
        }
        decode_asset(&self.read(raw, MAX_FILE_BYTES)?, version)
    }

    pub(super) fn resource_mode(&mut self) -> io::Result<bool> {
        self.index()?;
        Ok(self.packs.iter().any(|archive| {
            archive
                .entries()
                .iter()
                .any(|entry| entry.raw_name().eq_ignore_ascii_case(b"ysbin\\yscfg.ybn"))
        }))
    }

    pub(super) fn list(&mut self, raw: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        let path = name(raw).ok_or_else(|| invalid("invalid game asset directory"))?;
        let mut files = BTreeMap::new();
        if let Some(directory) = self.loose(&path)
            && directory.is_dir()
        {
            for item in fs::read_dir(directory)? {
                let item = item?;
                if item.file_type()?.is_file()
                    && let Some(filename) = item.file_name().to_str()
                {
                    add_filename(&mut files, filename)?;
                }
            }
        }
        let packed_only = files.is_empty();
        self.index()?;
        let prefix = path.to_ascii_lowercase() + "/";
        // Scene save records store indices into this list. The native archive
        // enumerator walks each packed index in order, rather than sorting names.
        for archive in &self.packs {
            for member in archive.entries() {
                if let Some(full) = name(member.raw_name()) {
                    let key = full.to_ascii_lowercase();
                    if key
                        .strip_prefix(&prefix)
                        .is_some_and(|leaf| !leaf.contains('/'))
                        && let Some((_, leaf)) = full.rsplit_once('/')
                    {
                        add_filename(&mut files, leaf)?;
                    }
                }
            }
        }
        let mut files: Vec<_> = files.into_values().collect();
        if packed_only {
            files.sort_unstable_by_key(|(order, _)| *order);
        }
        Ok(files.into_iter().map(|(_, name)| name).collect())
    }
}

fn add_filename(files: &mut BTreeMap<String, (usize, Vec<u8>)>, filename: &str) -> io::Result<()> {
    let key = filename.to_ascii_lowercase();
    if files.contains_key(&key) {
        return Ok(());
    }
    let (encoded, _, failed) = SHIFT_JIS.encode(filename);
    if !failed {
        if files.len() == MAX_DIRECTORY_FILES {
            return Err(invalid("too many files in the game asset directory"));
        }
        files.insert(key, (files.len(), encoded.into_owned()));
    }
    Ok(())
}

/// The canonical path that `path` names from the canonical folder `root`, if
/// it stays inside `root` once links and `..` resolve. Loose game files and
/// the folders FILEACT opens share this rule.
pub(super) fn inside(root: &Path, path: &Path) -> Option<PathBuf> {
    let path = root.join(path).canonicalize().ok()?;
    path.starts_with(root).then_some(path)
}

fn name(bytes: &[u8]) -> Option<String> {
    let name = SHIFT_JIS.decode_without_bom_handling_and_without_replacement(bytes)?;
    if name.starts_with(['/', '\\']) || name.contains(':') || name.contains('\0') {
        return None;
    }
    let mut path = String::new();
    for part in name
        .split(['/', '\\'])
        .filter(|part| !matches!(*part, "" | "."))
    {
        if part == ".." {
            return None;
        }
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(part);
    }
    (!path.is_empty()).then_some(path)
}

fn resource_update(path: &Path) -> u8 {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return 0;
    };
    let name = name.as_bytes();
    if name.len() == 11
        && name[..6].eq_ignore_ascii_case(b"update")
        && (b'1'..=b'9').contains(&name[6])
        && name[7..].eq_ignore_ascii_case(b".ypf")
    {
        name[6] - b'0'
    } else {
        0
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(super) fn canonical_name(raw: &[u8]) -> io::Result<Vec<u8>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid native resource path");
    if raw.starts_with(b"/")
        || raw.starts_with(b"\\")
        || raw.contains(&b':')
        || raw.contains(&0)
        || SHIFT_JIS
            .decode_without_bom_handling_and_without_replacement(raw)
            .is_none()
    {
        return Err(invalid());
    }
    // Split only single-byte separators. A CP932 trail byte can be 0x5c.
    let mut components = Vec::new();
    let mut start = 0;
    let mut position = 0;
    while position <= raw.len() {
        if position == raw.len() || matches!(raw[position], b'/' | b'\\') {
            let part = &raw[start..position];
            if part == b".." {
                if components.pop().is_none() {
                    return Err(invalid());
                }
            } else if !part.is_empty() && part != b"." {
                components.push(part);
            }
            start = position + 1;
        } else if matches!(raw[position], 0x81..=0x9f | 0xe0..=0xfc) {
            position += 1;
        }
        position += 1;
    }
    let mut name = components.join(&b'/');
    let mut position = 0;
    while position < name.len() {
        if matches!(name[position], 0x81..=0x9f | 0xe0..=0xfc) {
            position += 2;
        } else {
            name[position].make_ascii_lowercase();
            position += 1;
        }
    }
    Ok(name)
}

pub(super) fn native_name(name: &[u8]) -> Vec<u8> {
    let mut name = name.to_vec();
    let mut position = 0;
    while position < name.len() {
        if matches!(name[position], 0x81..=0x9f | 0xe0..=0xfc) {
            position += 2;
        } else {
            if name[position] == b'/' {
                name[position] = 0x5c;
            }
            position += 1;
        }
    }
    name
}
