use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use encoding_rs::SHIFT_JIS;
use yuris_core::vm::{FileAction, SaveStorage, SystemPaths};

use super::Partial;

#[cfg(any(windows, test))]
mod identity;

pub(super) struct Files {
    root: Option<PathBuf>,
    paths: Option<(u32, SystemPaths)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Located<'n> {
    Root { separator: bool },
    Entry(&'n [u8]),
}

impl Files {
    pub(super) fn for_run(
        game: &Path,
        version: Option<u32>,
        desktop: bool,
        override_root: Option<PathBuf>,
    ) -> io::Result<Option<Self>> {
        let supported = version.filter(|version| matches!(version, 247 | 290 | 481 | 500 | 555));
        if override_root.is_none() && (!desktop || supported.is_none()) {
            return Ok(None);
        }
        let paths = supported.map(|version| {
            // The older engines always save in the game's own folder.
            let modern = matches!(version, 481 | 555);
            let save_mode = if modern { save_mode(game) } else { 0 };
            #[cfg(windows)]
            let (app_data, documents) = if modern {
                yuris_desktop::system_folders()
            } else {
                (None, None)
            };
            #[cfg(not(windows))]
            let (app_data, documents) = (None, None);
            let paths = SystemPaths {
                save_path: (save_mode == 0).then(|| b"save\\".to_vec()),
                app_data,
                documents,
                save_mode,
            };
            (version, paths)
        });
        let root = override_root
            .map(std::path::absolute)
            .transpose()?
            .or_else(|| {
                paths
                    .as_ref()
                    .filter(|(_, paths)| paths.save_mode == 0)
                    .map(|_| game.join("save"))
            });
        Ok(Some(Self { root, paths }))
    }

    pub(super) fn system_paths(&self) -> Option<SystemPaths> {
        self.paths.as_ref().map(|(_, paths)| paths.clone())
    }

    #[cfg(windows)]
    pub(super) fn select_engine(&mut self, game: &Path, selected: &Path) -> io::Result<()> {
        let Some((version, paths)) = &self.paths else {
            return Ok(());
        };
        if !matches!(version, 481 | 555) || paths.save_mode == 0 {
            return Ok(());
        }
        let selected = fs::canonicalize(game.join(selected))?;
        if selected.parent() != Some(fs::canonicalize(game)?.as_path()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "save engine must be in the selected game directory",
            ));
        }
        let mut image = Vec::new();
        File::open(selected)?
            .take((identity::MAX_IMAGE + 1) as u64)
            .read_to_end(&mut image)?;
        let folder = yuris_desktop::save_folder(paths.save_mode);
        self.engine_paths(&image, folder);
        Ok(())
    }

    #[cfg(any(windows, test))]
    fn engine_paths(&mut self, image: &[u8], folder: Option<PathBuf>) {
        let Some((version, paths)) = &mut self.paths else {
            return;
        };
        if !matches!(version, 481 | 555) || paths.save_mode == 0 {
            return;
        }
        let Some(identity) = identity::identify(image) else {
            return;
        };
        let mut vendor = identity.vendor.clone();
        vendor.extend_from_slice(b"_SaveData");
        let (Ok(vendor_path), Ok(product_path)) =
            (Self::filename(&vendor), Self::filename(&identity.product))
        else {
            return;
        };
        let base = if paths.save_mode == 1 {
            &paths.app_data
        } else {
            &paths.documents
        };
        let Some(base) = base else { return };
        let mut raw = base.clone();
        let mut physical = folder;
        if paths.save_mode == 3 {
            raw.extend_from_slice(b"\\My Games");
            physical = physical.map(|path| path.join("My Games"));
        }
        raw.push(b'\\');
        raw.extend_from_slice(&vendor);
        raw.push(b'\\');
        raw.extend_from_slice(&identity.product);
        raw.extend_from_slice(b"\\save\\");
        paths.save_path = Some(raw);
        if self.root.is_none() {
            self.root = physical.map(|path| {
                path.join(vendor_path.as_ref())
                    .join(product_path.as_ref())
                    .join("save")
            });
        }
    }

    /// Where a native path lands in the save namespace. FILEINFO and FILEACT
    /// both resolve through this one prefix rule.
    fn locate<'n>(&self, name: &'n [u8]) -> Option<Located<'n>> {
        let (_, paths) = self.paths.as_ref()?;
        let prefix = paths.save_path.as_deref()?.strip_suffix(b"\\")?;
        if name.len() < prefix.len() {
            return None;
        }
        let base_len = match paths.save_mode {
            1 => paths.app_data.as_ref()?.len(),
            2 | 3 => paths.documents.as_ref()?.len(),
            _ => 0,
        };
        let (base, suffix) = prefix.split_at_checked(base_len)?;
        let (query_base, query_suffix) = name[..prefix.len()].split_at(base_len);
        let same_base = query_base == base || {
            #[cfg(windows)]
            {
                yuris_desktop::ansi_path_equal(query_base, base)
            }
            #[cfg(not(windows))]
            {
                false
            }
        };
        if !same_base || !path_prefix_equal(query_suffix, suffix) {
            return None;
        }
        if name.len() == prefix.len() {
            return Some(Located::Root { separator: false });
        }
        if !matches!(name[prefix.len()], b'/' | b'\\') {
            return None;
        }
        Some(match &name[prefix.len() + 1..] {
            [] => Located::Root { separator: true },
            tail => Located::Entry(tail),
        })
    }

    pub(super) fn size(&self, name: &[u8], folder: bool) -> Option<io::Result<Option<u64>>> {
        let (version, _) = self.paths.as_ref()?;
        let located = self.locate(name)?;
        let root_with_separator = located == Located::Root { separator: true };
        if root_with_separator && (folder || matches!(version, 247 | 481 | 500)) {
            return Some(Ok(None));
        }
        Some((|| {
            let root = self.root()?;
            let path = match located {
                Located::Root { .. } => root.to_path_buf(),
                Located::Entry(tail) => root.join(Self::filename(tail)?.as_ref()),
            };
            match fs::symlink_metadata(path) {
                Ok(metadata) if folder && metadata.is_dir() => Ok(Some(0)),
                Ok(metadata) if !folder && metadata.file_type().is_file() => {
                    if metadata.len() > u64::from(u32::MAX) {
                        return Err(io::Error::new(
                            io::ErrorKind::Unsupported,
                            "large save file metadata",
                        ));
                    }
                    Ok(Some(if root_with_separator {
                        0
                    } else {
                        metadata.len()
                    }))
                }
                Ok(_) => Ok(None),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error),
            }
        })())
    }

    /// FILEACT inside the save folder. Paths elsewhere, nested folders and
    /// names the store cannot hold stay undone (false). The engine ignores
    /// every API failure, so a failed operation here is complete as well.
    pub(super) fn file_action(&self, action: FileAction<'_>) -> bool {
        let Ok(root) = self.root() else {
            return false;
        };
        match action {
            // The shell, not the store, opens pages and folders.
            FileAction::OpenUrl(_) | FileAction::OpenFolder(_) | FileAction::ExportImage { .. } => {
                return false;
            }
            FileAction::CreateFolder(folder) => {
                if !matches!(self.locate(folder), Some(Located::Root { .. })) {
                    return false;
                }
                let _ = fs::create_dir_all(root);
            }
            FileAction::RemoveFolder(folder) => {
                if !matches!(self.locate(folder), Some(Located::Root { .. })) {
                    return false;
                }
                let _ = fs::remove_dir(root);
            }
            FileAction::DeleteFile(file) => match self.locate(file) {
                // DeleteFileA does not remove a folder.
                Some(Located::Root { .. }) => {}
                Some(Located::Entry(name)) => {
                    let Ok(name) = Self::filename(name) else {
                        return false;
                    };
                    let _ = fs::remove_file(root.join(name.as_ref()));
                }
                None => return false,
            },
            FileAction::Copy { from, to } => match (self.locate(from), self.locate(to)) {
                (Some(Located::Entry(from)), Some(Located::Entry(to))) => {
                    let (Ok(source), Ok(_)) = (Self::filename(from), Self::filename(to)) else {
                        return false;
                    };
                    let _ = File::open(root.join(source.as_ref())).and_then(|mut source| {
                        if !source.metadata()?.is_file() {
                            return Err(io::ErrorKind::InvalidInput.into());
                        }
                        // A folder or link at the destination makes this fail.
                        // CopyFileA does not wait for the disk either, and
                        // autosaves copy a score of files in a row.
                        self.replace(to, |file| {
                            io::copy(&mut source, file)?;
                            file.flush()
                        })
                    });
                }
                // CopyFileA neither copies a folder nor writes over one.
                (Some(_), Some(_)) => {}
                _ => return false,
            },
        }
        true
    }

    /// The rest of a native path below the engine's save folder, empty for
    /// the folder itself, if the path lies there.
    pub(super) fn below<'n>(&self, name: &'n [u8]) -> Option<&'n [u8]> {
        Some(match self.locate(name)? {
            Located::Root { .. } => b"",
            Located::Entry(rest) => rest,
        })
    }

    /// The folder that holds the saves in this run.
    pub(super) fn root(&self) -> io::Result<&Path> {
        self.root.as_deref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "save path requires a selected engine image",
            )
        })
    }

    pub(super) fn filename(name: &[u8]) -> io::Result<std::borrow::Cow<'_, str>> {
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
        Ok(name)
    }

    fn path(&self, name: &[u8]) -> io::Result<PathBuf> {
        let path = self.root()?.join(Self::filename(name)?.as_ref());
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

    pub(super) fn replace(
        &self,
        name: &[u8],
        write: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        let target = self.path(name)?;
        fs::create_dir_all(self.root()?)?;
        let partial = Partial::unchecked(target)?;
        let mut file = partial.open()?;
        write(&mut file)?;
        drop(file);
        partial.keep()
    }
}

fn path_prefix_equal(left: &[u8], right: &[u8]) -> bool {
    if left == right {
        return true;
    }
    match (
        SHIFT_JIS.decode_without_bom_handling_and_without_replacement(left),
        SHIFT_JIS.decode_without_bom_handling_and_without_replacement(right),
    ) {
        (Some(left), Some(right)) => {
            let path_char = |ch: char| {
                if ch == '/' {
                    '\\'
                } else {
                    ch.to_ascii_lowercase()
                }
            };
            left.chars().map(path_char).eq(right.chars().map(path_char))
        }
        _ => false,
    }
}

fn save_mode(game: &Path) -> u8 {
    let mut bytes = [0u8; 128];
    if let Ok(mut file) = File::open(game.join("yssfs.dat")) {
        let mut offset = 0;
        while offset < bytes.len() {
            match file.read(&mut bytes[offset..]) {
                Ok(0) | Err(_) => break,
                Ok(count) => offset += count,
            }
        }
    }
    match u32::from_le_bytes(bytes[84..88].try_into().unwrap()) {
        mode @ 0..=3 => mode as u8,
        _ => 0,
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
                root: Some(self.0.join("save")),
                paths: None,
            }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    pub(super) fn drapri_image() -> Option<Vec<u8>> {
        let Some(samples) = std::env::var_os("YURIS_SAMPLES") else {
            eprintln!("skipped engine identity sample: YURIS_SAMPLES is unset");
            return None;
        };
        Some(
            fs::read_dir(PathBuf::from(samples).join("drapri/unpacked"))
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.path().join("drapri.exe"))
                .find(|path| path.is_file())
                .map(fs::read)
                .expect("Drapri engine sample")
                .unwrap(),
        )
    }

    #[test]
    fn selected_modern_engine_resolves_all_three_natural_save_modes() {
        let Some(image) = drapri_image() else { return };
        for mode in 1u8..=3 {
            let fixture = Folder::new();
            let mut settings = [0; 128];
            settings[84..88].copy_from_slice(&u32::from(mode).to_le_bytes());
            fs::write(fixture.0.join("yssfs.dat"), settings).unwrap();
            let mut store = Files::for_run(&fixture.0, Some(555), true, None)
                .unwrap()
                .unwrap();
            let paths = &mut store.paths.as_mut().unwrap().1;
            paths.app_data = Some(b"C:\\Profile\\AppData".to_vec());
            paths.documents = Some(b"C:\\Profile\\Documents".to_vec());
            let physical = fixture.0.join("known-folder");
            store.engine_paths(&image, Some(physical.clone()));
            let (mut raw, mut expected) = if mode == 1 {
                (b"C:\\Profile\\AppData".to_vec(), physical)
            } else {
                (b"C:\\Profile\\Documents".to_vec(), physical)
            };
            if mode == 3 {
                raw.extend_from_slice(b"\\My Games");
                expected = expected.join("My Games");
            }
            raw.extend_from_slice(b"\\Whirlpool_SaveData\\drapri\\save\\");
            expected = expected.join("Whirlpool_SaveData/drapri/save");
            assert_eq!(store.system_paths().unwrap().save_path, Some(raw.clone()));
            assert_eq!(store.root.as_ref(), Some(&expected));
            assert_eq!(store.read(b"config.sd", 17).unwrap(), None);
            assert!(!expected.exists(), "reading must not create save folders");
            store.write(b"config.sd", &[b'x'; 17]).unwrap();
            assert_eq!(fs::read(expected.join("config.sd")).unwrap(), [b'x'; 17]);
            assert_eq!(store.read(b"config.sd", 17).unwrap().unwrap(), [b'x'; 17]);
            let file = [raw.as_slice(), b"config.sd"].concat();
            assert_eq!(store.size(&file, false).unwrap().unwrap(), Some(17));
            assert_eq!(
                store.size(&raw[..raw.len() - 1], true).unwrap().unwrap(),
                Some(0)
            );
            assert!(store.size(b"save\\config.sd", false).is_none());
        }
    }

    #[test]
    fn unknown_save_identity_and_missing_folders_remain_unknown() {
        let fixture = Folder::new();
        let mut settings = [0; 128];
        settings[84..88].copy_from_slice(&2u32.to_le_bytes());
        fs::write(fixture.0.join("yssfs.dat"), settings).unwrap();
        let mut store = Files::for_run(&fixture.0, Some(555), true, None)
            .unwrap()
            .unwrap();
        store.engine_paths(b"not an image", Some(fixture.0.join("unused")));
        assert_eq!(store.system_paths().unwrap().save_path, None);
        assert_eq!(
            store.read(b"missing.sd", 4).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert!(!fixture.0.join("unused").exists());
        if let Some(image) = drapri_image() {
            store.paths.as_mut().unwrap().1.documents = None;
            store.engine_paths(&image, Some(fixture.0.join("unused")));
            assert_eq!(store.system_paths().unwrap().save_path, None);
            assert!(store.root.is_none());
        }
    }

    #[test]
    fn save_path_case_comparison_does_not_fold_cp932_trail_bytes() {
        assert!(path_prefix_equal(b"C:\\GAME\\save", b"c:\\game\\SAVE"));
        assert!(path_prefix_equal(
            b"C:\\\x81\x41\\save",
            b"c:\\\x81\x41\\SAVE"
        ));
        assert!(!path_prefix_equal(
            b"C:\\\x81\x41\\save",
            b"C:\\\x81\x61\\save"
        ));
    }

    #[cfg(windows)]
    #[test]
    fn absolute_fileinfo_accepts_path_aliases_and_keeps_cp932_characters() {
        let folder = Folder::new();
        let mut store = Files {
            root: Some(folder.0.join("physical-store")),
            paths: Some((
                555,
                SystemPaths {
                    save_path: Some(
                        b"C:\\Documents\\Vendor_SaveData\\\x81\x41\x83\x5c\\save\\".to_vec(),
                    ),
                    app_data: None,
                    documents: Some(b"C:\\Documents".to_vec()),
                    save_mode: 2,
                },
            )),
        };
        store.write(b"probe.sd", b"native-data").unwrap();
        for query in [
            b"C:\\Documents\\Vendor_SaveData\\\x81\x41\x83\x5c\\save\\probe.sd".as_slice(),
            b"c:\\documents\\vendor_savedata\\\x81\x41\x83\x5c\\SAVE\\probe.sd",
            b"C:/Documents/Vendor_SaveData/\x81\x41\x83\x5c/save/probe.sd",
        ] {
            assert_eq!(
                store.size(query, false).map(Result::unwrap),
                Some(Some(11)),
                "FILEINFO path alias: {query:?}"
            );
        }
        assert!(
            store
                .size(
                    b"C:/Documents/Vendor_SaveData/\x81\x61\x83\x5c/save/probe.sd",
                    false
                )
                .is_none(),
            "a CP932 trail byte must not be folded as ASCII"
        );
        assert!(
            store
                .size(
                    b"C:/Documents/Vendor_SaveData/\x81\x41\x83/save/probe.sd",
                    false
                )
                .is_none(),
            "a CP932 trail byte must not become a separator"
        );
    }

    #[cfg(windows)]
    #[test]
    fn fileinfo_compares_the_system_base_and_identity_in_their_own_encodings() {
        let folder = Folder::new();
        let base = yuris_desktop::testing::ansi_bytes("C:\\Profile\\with-与\\Documents").unwrap();
        let alias = yuris_desktop::testing::ansi_bytes("c:/profile/with-与/DOCUMENTS").unwrap();
        for mode in 1..=3 {
            let mut prefix = base.clone();
            let mut query = alias.clone();
            if mode == 3 {
                prefix.extend_from_slice(b"\\My Games");
                query.extend_from_slice(b"/my games");
            }
            prefix.extend_from_slice(b"\\Vendor_SaveData\\\x81\x41\x83\x5c\\save\\");
            query.extend_from_slice(b"/vendor_savedata/\x81\x41\x83\x5c/SAVE/probe.sd");
            let mut store = Files {
                root: Some(folder.0.join(format!("physical-{mode}"))),
                paths: Some((
                    555,
                    SystemPaths {
                        save_path: Some(prefix),
                        app_data: Some(base.clone()),
                        documents: Some(base.clone()),
                        save_mode: mode,
                    },
                )),
            };
            store.write(b"probe.sd", b"native-data").unwrap();
            assert_eq!(
                store.size(&query, false).map(Result::unwrap),
                Some(Some(11)),
                "FILEINFO must keep the active-ACP base separate from CP932 in mode {mode}"
            );
        }
    }

    #[test]
    fn identity_components_cannot_escape_the_store_and_keep_cp932_pairs() {
        let Some(image) = drapri_image() else { return };
        let original = [identity::identify(&image).unwrap().product, vec![0]].concat();
        let replace_product = |value: &[u8]| {
            for (offset, bytes) in image.windows(original.len()).enumerate() {
                if bytes != original {
                    continue;
                }
                let mut modified = image.clone();
                modified[offset..offset + value.len()].copy_from_slice(value);
                modified[offset + value.len()] = 0;
                if identity::identify(&modified).is_some_and(|identity| identity.product == value) {
                    return modified;
                }
            }
            panic!("no referenced product literal in the sample");
        };
        for value in [b"..".as_slice(), b"../x", b"CON", b"\x81", b"\x83\x5c"] {
            let fixture = Folder::new();
            let mut settings = [0; 128];
            settings[84..88].copy_from_slice(&1u32.to_le_bytes());
            fs::write(fixture.0.join("yssfs.dat"), settings).unwrap();
            let mut store = Files::for_run(&fixture.0, Some(555), true, None)
                .unwrap()
                .unwrap();
            store.paths.as_mut().unwrap().1.app_data = Some(b"C:\\Profile".to_vec());
            store.engine_paths(&replace_product(value), Some(fixture.0.join("folder")));
            if value == b"\x83\x5c" {
                let expected = fixture.0.join("folder/Whirlpool_SaveData/ソ/save");
                assert_eq!(store.root.as_ref(), Some(&expected));
                store.write(b"\x83\x5c.sd", b"pair").unwrap();
                assert_eq!(fs::read(expected.join("ソ.sd")).unwrap(), b"pair");
            } else {
                assert!(
                    store.root.is_none(),
                    "unsafe or invalid component: {value:?}"
                );
                assert_eq!(store.system_paths().unwrap().save_path, None);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn selected_engine_is_local_and_keeps_an_explicit_physical_override() {
        let Some(image) = drapri_image() else { return };
        let game = Folder::new();
        let outside = Folder::new();
        fs::write(outside.0.join("engine.exe"), &image).unwrap();
        let mut settings = [0; 128];
        settings[84..88].copy_from_slice(&3u32.to_le_bytes());
        fs::write(game.0.join("yssfs.dat"), settings).unwrap();
        let physical = game.0.join("explicit-store");
        let mut store = Files::for_run(&game.0, Some(555), true, Some(physical.clone()))
            .unwrap()
            .unwrap();
        assert_eq!(
            store
                .select_engine(&game.0, &outside.0.join("engine.exe"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        fs::write(game.0.join("engine.exe"), &image).unwrap();
        store
            .select_engine(&game.0, Path::new("engine.exe"))
            .unwrap();
        assert_eq!(store.root.as_ref(), Some(&physical));
        assert!(
            store
                .system_paths()
                .unwrap()
                .save_path
                .unwrap()
                .ends_with(b"\\My Games\\Whirlpool_SaveData\\drapri\\save\\")
        );
        assert!(!physical.exists());
        store.write(b"probe.sd", b"saved").unwrap();
        assert_eq!(fs::read(physical.join("probe.sd")).unwrap(), b"saved");
        assert!(
            crate::run::play_game(&game.0, &["--save-engine".into()])
                .unwrap_err()
                .to_string()
                .contains("requires an executable")
        );
    }

    #[test]
    fn modern_desktop_mode_zero_uses_one_lazy_game_save_root() {
        for version in [481, 555] {
            let folder = Folder::new();
            let root = folder.0.join("save");
            let mut store = Files::for_run(&folder.0, Some(version), true, None)
                .unwrap()
                .expect("natural desktop storage");
            let paths = store.system_paths().unwrap();
            assert_eq!(paths.save_path.as_deref(), Some(b"save\\".as_slice()));
            assert_eq!(paths.save_mode, 0);
            assert!(!root.exists());
            assert_eq!(store.read(b"missing.sd", 8).unwrap(), None);
            assert_eq!(
                store.size(b"save\\missing.sd", false).unwrap().unwrap(),
                None
            );
            assert!(!root.exists());
            store.write(b"test.sd", b"saved").unwrap();
            assert_eq!(fs::read(root.join("test.sd")).unwrap(), b"saved");
            assert_eq!(store.read(b"test.sd", 5).unwrap().unwrap(), b"saved");
            assert_eq!(
                store.size(b"save\\test.sd", false).unwrap().unwrap(),
                Some(5)
            );
            assert_eq!(store.size(b"SAVE/", true).unwrap().unwrap(), None);
        }
    }

    #[test]
    fn save_root_queries_keep_native_version_and_trailing_separator_rules() {
        for version in [247, 481, 500, 555] {
            let folder = Folder::new();
            let store = Files::for_run(&folder.0, Some(version), true, None)
                .unwrap()
                .unwrap();
            for name in [b"save".as_slice(), b"save\\", b"SAVE/"] {
                for is_folder in [false, true] {
                    assert_eq!(store.size(name, is_folder).unwrap().unwrap(), None);
                }
            }
            let root = folder.0.join("save");
            fs::create_dir(&root).unwrap();
            assert_eq!(store.size(b"save", true).unwrap().unwrap(), Some(0));
            for name in [b"save".as_slice(), b"save\\", b"SAVE/"] {
                assert_eq!(store.size(name, false).unwrap().unwrap(), None);
            }
            assert_eq!(store.size(b"save\\", true).unwrap().unwrap(), None);
            fs::remove_dir(&root).unwrap();
            fs::write(&root, [b'x'; 17]).unwrap();
            assert_eq!(store.size(b"save", false).unwrap().unwrap(), Some(17));
            let trailing = if version == 555 { Some(0) } else { None };
            assert_eq!(store.size(b"save\\", false).unwrap().unwrap(), trailing);
            assert_eq!(store.size(b"save", true).unwrap().unwrap(), None);
            assert_eq!(store.size(b"save\\", true).unwrap().unwrap(), None);
        }
    }

    #[test]
    fn headless_and_unknown_versions_do_not_enable_natural_storage() {
        let folder = Folder::new();
        for version in [247, 290, 481, 500, 555] {
            assert!(
                Files::for_run(&folder.0, Some(version), false, None)
                    .unwrap()
                    .is_none()
            );
        }
        for version in [None, Some(499)] {
            assert!(
                Files::for_run(&folder.0, version, true, None)
                    .unwrap()
                    .is_none()
            );
        }
        assert!(!folder.0.join("save").exists());
    }

    #[test]
    fn older_desktop_versions_use_their_fixed_save_directory() {
        for version in [247, 290, 500] {
            older_desktop_store(version);
        }
    }

    fn older_desktop_store(version: u32) {
        let folder = Folder::new();
        // These engines do not read the modern save mode.
        let mut settings = [0; 128];
        settings[84..88].copy_from_slice(&2u32.to_le_bytes());
        fs::write(folder.0.join("yssfs.dat"), settings).unwrap();
        let root = folder.0.join("save");
        let mut store = Files::for_run(&folder.0, Some(version), true, None)
            .unwrap()
            .expect("desktop storage");
        assert_eq!(store.system_paths().unwrap().save_mode, 0);
        assert_eq!(
            store.system_paths().unwrap().save_path.as_deref(),
            Some(b"save\\".as_slice())
        );
        assert!(!root.exists());
        assert_eq!(store.read(b"settings.sd", 8).unwrap(), None);
        assert!(!root.exists());
        store.write(b"settings.sd", b"settings").unwrap();
        assert_eq!(fs::read(root.join("settings.sd")).unwrap(), b"settings");
        assert_eq!(
            store.size(b"save\\settings.sd", false).unwrap().unwrap(),
            Some(8)
        );
        assert_eq!(store.read(b"settings.sd", 8).unwrap().unwrap(), b"settings");
    }

    #[test]
    fn older_explicit_storage_supplies_the_same_fileinfo_namespace() {
        for version in [247, 290, 500] {
            let folder = Folder::new();
            let root = folder.0.join("isolated");
            let mut store = Files::for_run(&folder.0, Some(version), false, Some(root.clone()))
                .unwrap()
                .unwrap();
            store.write(b"settings.sd", b"isolated").unwrap();
            assert_eq!(
                store.size(b"save\\settings.sd", false).unwrap().unwrap(),
                Some(8)
            );
            assert_eq!(store.read(b"settings.sd", 8).unwrap().unwrap(), b"isolated");
            assert!(!folder.0.join("save").exists());
        }
    }

    #[test]
    fn explicit_storage_and_fileinfo_share_the_native_prefix() {
        let folder = Folder::new();
        fs::create_dir(folder.0.join("save")).unwrap();
        fs::write(folder.0.join("save/config.sd"), b"other").unwrap();
        let root = folder.0.join("isolated");
        let mut store = Files::for_run(&folder.0, Some(555), false, Some(root.clone()))
            .unwrap()
            .unwrap();
        store.write(b"config.sd", b"isolated").unwrap();
        store.write(b"\x83\x5c.sd", b"pair").unwrap();
        assert_eq!(
            store.size(b"save\\config.sd", false).unwrap().unwrap(),
            Some(8)
        );
        assert_eq!(
            store.size(b"SaVe/\x83\x5c.sd", false).unwrap().unwrap(),
            Some(4)
        );
        assert_eq!(store.size(b"save", true).unwrap().unwrap(), Some(0));
        for name in [
            b"config.sd".as_slice(),
            b"save2/config.sd",
            b"saves/config.sd",
        ] {
            assert!(store.size(name, false).is_none(), "{name:?}");
        }
        assert_eq!(fs::read(folder.0.join("save/config.sd")).unwrap(), b"other");
        assert_eq!(fs::read(root.join("config.sd")).unwrap(), b"isolated");
    }

    #[test]
    fn identity_dependent_modes_remain_unknown_without_a_selected_image() {
        for version in [481, 555] {
            for mode in 1..=3u32 {
                let folder = Folder::new();
                let mut bytes = vec![0; 128];
                bytes[84..88].copy_from_slice(&mode.to_le_bytes());
                fs::write(folder.0.join("yssfs.dat"), bytes).unwrap();
                let mut store = Files::for_run(&folder.0, Some(version), true, None)
                    .unwrap()
                    .expect("unknown storage context");
                let paths = store.system_paths().unwrap();
                assert_eq!(paths.save_mode, mode as u8);
                assert!(paths.save_path.is_none());
                assert_eq!(
                    store.write(b"test.sd", b"data").unwrap_err().kind(),
                    io::ErrorKind::Unsupported
                );
                assert!(!folder.0.join("save").exists());
            }
        }
    }

    #[test]
    fn save_mode_uses_zero_padded_word_21_and_ignores_invalid_values() {
        let cases = [
            (0, 0u32, 0u8),
            (85, 1, 1),
            (86, 2, 2),
            (87, 3, 3),
            (88, 4, 0),
            (86, 256, 0),
            (160, 3, 3),
        ];
        for version in [481, 555] {
            for (len, word, expected) in cases {
                let folder = Folder::new();
                let mut bytes = vec![0; len];
                for (offset, byte) in word.to_le_bytes().into_iter().enumerate() {
                    if let Some(target) = bytes.get_mut(84 + offset) {
                        *target = byte;
                    }
                }
                fs::write(folder.0.join("yssfs.dat"), bytes).unwrap();
                let store = Files::for_run(&folder.0, Some(version), true, None)
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    store.system_paths().unwrap().save_mode,
                    expected,
                    "{version}/{len}/{word}"
                );
                assert!(!folder.0.join("save").exists());
            }
        }
    }

    #[test]
    fn bounded_reads_do_not_create_the_save_directory() {
        let folder = Folder::new();
        let mut store = folder.store();
        assert_eq!(store.read(b"missing.sd", 8).unwrap(), None);
        assert!(!store.root().unwrap().exists());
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
            assert_eq!(
                fs::read(store.root().unwrap().join("test.sd")).unwrap(),
                b"previous"
            );
            assert_eq!(fs::read_dir(store.root().unwrap()).unwrap().count(), 1);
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
            .open(store.root().unwrap().join("test.sd"))
            .unwrap();
        assert!(store.write(b"test.sd", b"replacement").is_err());
        drop(locked);
        assert_eq!(
            fs::read(store.root().unwrap().join("test.sd")).unwrap(),
            b"previous"
        );
        assert_eq!(fs::read_dir(store.root().unwrap()).unwrap().count(), 1);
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
        assert_eq!(fs::read_dir(store.root().unwrap()).unwrap().count(), 1);
    }
}
