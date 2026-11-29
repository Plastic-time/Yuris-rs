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

pub(super) struct Assets {
    root: PathBuf,
    packs: Vec<Archive<File>>,
    members: BTreeMap<String, (usize, usize)>,
    indexed: bool,
}

impl Assets {
    pub(super) fn new(root: &Path) -> io::Result<Self> {
        Ok(Self {
            root: root.canonicalize()?,
            packs: Vec::new(),
            members: BTreeMap::new(),
            indexed: false,
        })
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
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
                    self.members
                        .entry(name.to_ascii_lowercase())
                        .or_insert((self.packs.len(), index));
                }
            }
            self.packs.push(archive);
        }
        self.indexed = true;
        Ok(())
    }

    fn loose(&self, path: &str) -> Option<PathBuf> {
        let path = self.root.join(path).canonicalize().ok()?;
        path.starts_with(&self.root).then_some(path)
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
        self.index()?;
        let prefix = path.to_ascii_lowercase() + "/";
        for (key, &(archive, index)) in self.members.range(prefix.clone()..) {
            let Some(leaf) = key.strip_prefix(&prefix) else {
                break;
            };
            if !leaf.contains('/') {
                let member = &self.packs[archive].entries()[index];
                if let Some(full) = name(member.raw_name())
                    && let Some((_, leaf)) = full.rsplit_once('/')
                {
                    add_filename(&mut files, leaf)?;
                }
            }
        }
        Ok(files.into_values().collect())
    }
}

fn add_filename(files: &mut BTreeMap<String, Vec<u8>>, filename: &str) -> io::Result<()> {
    let key = filename.to_ascii_lowercase();
    if files.contains_key(&key) {
        return Ok(());
    }
    let (encoded, _, failed) = SHIFT_JIS.encode(filename);
    if !failed {
        if files.len() == MAX_DIRECTORY_FILES {
            return Err(invalid("too many files in the game asset directory"));
        }
        files.insert(key, encoded.into_owned());
    }
    Ok(())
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

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
