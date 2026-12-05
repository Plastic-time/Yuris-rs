use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use encoding_rs::SHIFT_JIS;
use yuris_core::vm::{SaveStorage, SystemPaths};

use super::Partial;

pub(super) struct Files {
    root: PathBuf,
}

impl Files {
    pub(super) fn for_run(
        _game: &Path,
        _version: Option<u32>,
        _desktop: bool,
        override_root: Option<PathBuf>,
    ) -> io::Result<Option<Self>> {
        Ok(override_root.map(|root| Self { root }))
    }

    pub(super) fn system_paths(&self) -> Option<SystemPaths> {
        None
    }

    pub(super) fn size(&self, _name: &[u8], _folder: bool) -> Option<io::Result<Option<u64>>> {
        None
    }

    fn path(&self, name: &[u8]) -> io::Result<PathBuf> {
        let name = SHIFT_JIS
            .decode_without_bom_handling_and_without_replacement(name)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid save filename encoding",
                )
            })?;
        let stem = name
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ["COM", "LPT"].iter().any(|prefix| {
                stem.strip_prefix(prefix).is_some_and(|number| {
                    number.len() == 1 && matches!(number.as_bytes()[0], b'1'..=b'9')
                })
            });
        if name.is_empty()
            || device
            || name.ends_with(['.', ' '])
            || name
                .chars()
                .any(|ch| ch < ' ' || "\\/:<>\"|?*".contains(ch))
            || Path::new(name.as_ref()).components().count() != 1
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid save filename",
            ));
        }
        let path = self.root.join(name.as_ref());
        match fs::symlink_metadata(&path) {
            Ok(metadata) if !metadata.file_type().is_file() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "save is not a regular file",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(path)
    }

    fn replace(
        &self,
        name: &[u8],
        write: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        let target = self.path(name)?;
        fs::create_dir_all(&self.root)?;
        let partial = Partial::unchecked(target)?;
        let mut file = partial.open()?;
        write(&mut file)?;
        drop(file);
        partial.keep()
    }
}

impl SaveStorage for Files {
    fn read(&mut self, name: &[u8], limit: usize) -> io::Result<Option<Vec<u8>>> {
        let path = self.path(name)?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if file.metadata()?.len() > limit as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "save exceeds byte limit",
            ));
        }
        let mut bytes = Vec::new();
        file.take(limit.saturating_add(1) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "save exceeds byte limit",
            ));
        }
        Ok(Some(bytes))
    }

    fn write(&mut self, name: &[u8], bytes: &[u8]) -> io::Result<()> {
        self.replace(name, |file| {
            file.write_all(bytes)?;
            file.flush()?;
            file.sync_all()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            loop {
                let path = std::env::temp_dir().join(format!(
                    "yuris-save-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => panic!("cannot create save fixture: {error}"),
                }
            }
        }
        fn store(&self) -> Files {
            Files {
                root: self.0.join("save"),
            }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn bounded_reads_do_not_create_the_save_directory() {
        let folder = Folder::new();
        let mut store = folder.store();
        assert_eq!(store.read(b"missing.sd", 8).unwrap(), None);
        assert!(!store.root.exists());
        store.write(b"test.sd", b"123456789").unwrap();
        assert!(store.read(b"test.sd", 8).is_err());
        assert_eq!(store.read(b"test.sd", 9).unwrap().unwrap(), b"123456789");
    }

    #[test]
    fn failed_writes_keep_the_previous_file_and_remove_the_partial() {
        let folder = Folder::new();
        let mut store = folder.store();
        store.write(b"test.sd", b"previous").unwrap();
        for after_bytes in [false, true] {
            let error = store.replace(b"test.sd", |file| {
                if after_bytes {
                    file.write_all(b"incomplete")?;
                }
                Err(io::Error::other("injected output failure"))
            });
            assert!(error.is_err());
            assert_eq!(fs::read(store.root.join("test.sd")).unwrap(), b"previous");
            assert_eq!(fs::read_dir(&store.root).unwrap().count(), 1);
        }
    }

    #[cfg(windows)]
    #[test]
    fn failed_replacement_keeps_the_previous_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = Folder::new();
        let mut store = folder.store();
        store.write(b"test.sd", b"previous").unwrap();
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(store.root.join("test.sd"))
            .unwrap();
        assert!(store.write(b"test.sd", b"replacement").is_err());
        drop(locked);
        assert_eq!(fs::read(store.root.join("test.sd")).unwrap(), b"previous");
        assert_eq!(fs::read_dir(&store.root).unwrap().count(), 1);
    }

    #[test]
    fn filenames_stay_in_the_store_and_preserve_cp932_pairs() {
        let folder = Folder::new();
        let mut store = folder.store();
        for name in [
            b"../escape.sd".as_slice(),
            b"sub/file.sd",
            b"C:escape.sd",
            b"NUL.sd",
            b"con.sd",
            b"COM1.sd",
            b"test.sd ",
            b"\0.sd",
            b"\x81",
        ] {
            assert!(store.write(name, b"new").is_err(), "{name:?}");
        }
        // The second byte of this CP932 character is an ASCII backslash.
        store.write(b"\x83\x5c.sd", b"pair").unwrap();
        assert_eq!(store.read(b"\x83\x5c.sd", 4).unwrap().unwrap(), b"pair");
        assert_eq!(fs::read_dir(&store.root).unwrap().count(), 1);
    }
}
