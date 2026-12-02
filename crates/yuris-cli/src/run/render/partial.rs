use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use crate::Result;

/// A file that replaces its target when it is complete, and that is removed
/// when the command fails.
pub(in crate::run) struct Partial {
    partial: PathBuf,
    target: PathBuf,
}

impl Partial {
    /// `other` is the second output of the command. It must be another file.
    pub(super) fn new(target: &Path, other: &Path) -> Result<Self> {
        let target = resolve(target)?;
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            // Two spellings of a new file have no identity to compare, so the
            // file has to exist for a moment.
            Ok(file) => {
                drop(file);
                let same = same_file(&target, other);
                fs::remove_file(&target)?;
                if same? {
                    return Err(SAME.into());
                }
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if same_file(&target, other)? {
                    return Err(SAME.into());
                }
                if !target.metadata()?.is_file() {
                    return Err("--sound requires a regular file".into());
                }
            }
            Err(error) => return Err(error.into()),
        }
        Self::unchecked(target).map_err(Into::into)
    }

    pub(in crate::run) fn unchecked(target: PathBuf) -> io::Result<Self> {
        let folder = target.parent().unwrap_or(Path::new("."));
        for number in 0_u32.. {
            let partial = folder.join(format!("yuris-{}-{number}.partial", std::process::id()));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&partial)
            {
                Ok(_) => return Ok(Self { partial, target }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other("no name for a partial output file"))
    }

    pub(in crate::run) fn open(&self) -> io::Result<File> {
        File::create(&self.partial)
    }

    pub(in crate::run) fn keep(self) -> io::Result<()> {
        fs::rename(&self.partial, &self.target)
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        // A kept file has moved away.
        let _ = fs::remove_file(&self.partial);
    }
}

const SAME: &str = "--sound and --out require different files";

fn resolve(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    match path.canonicalize() {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::other("missing output filename"))?;
            Ok(path
                .parent()
                .unwrap_or(Path::new("."))
                .canonicalize()?
                .join(name))
        }
        Err(error) => Err(error),
    }
}

#[cfg(windows)]
fn same_file(left: &Path, right: &Path) -> io::Result<bool> {
    yuris_desktop::same_file(left, right)
}

#[cfg(not(windows))]
fn same_file(left: &Path, right: &Path) -> io::Result<bool> {
    let identity = |path: &Path| match path.metadata() {
        #[cfg(unix)]
        Ok(metadata) => {
            use std::os::unix::fs::MetadataExt;
            Ok(Some((metadata.dev(), metadata.ino(), PathBuf::new())))
        }
        #[cfg(not(unix))]
        Ok(_) => Ok(Some((0, 0, path.canonicalize()?))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };
    let left = identity(left)?;
    Ok(left.is_some() && left == identity(right)?)
}
