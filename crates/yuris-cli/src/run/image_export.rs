use std::fs::{self, File, Metadata};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use encoding_rs::SHIFT_JIS;

use super::render::partial::Partial;
use super::save::Files;

/// Map a native game-relative output to the host's export root. Absolute
/// names must be below the game folder. No path component may escape or
/// follow a link. Only the completed image replaces an existing file.
pub(super) fn write(
    game: &Path,
    root: &Path,
    name: &[u8],
    encode: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let text = SHIFT_JIS
        .decode_without_bom_handling_and_without_replacement(name)
        .ok_or_else(|| invalid("export filename encoding"))?;
    // Decode first: a CP932 trail byte 0x5c is not a path separator.
    let path = PathBuf::from(text.replace('\\', "/"));
    let path = if path.is_absolute() {
        let mut pieces = path.components();
        for expected in game.components() {
            let actual = pieces
                .next()
                .ok_or_else(|| invalid("export outside game folder"))?;
            if !same_component(actual, expected) {
                return Err(invalid("export outside game folder"));
            }
        }
        pieces.as_path().to_path_buf()
    } else {
        path
    };
    let names = path
        .components()
        .map(|part| match part {
            Component::Normal(name) => {
                let name = name
                    .to_str()
                    .ok_or_else(|| invalid("export filename encoding"))?;
                let (bytes, _, error) = SHIFT_JIS.encode(name);
                if error {
                    return Err(invalid("export filename encoding"));
                }
                Files::filename(&bytes)?;
                Ok(name.to_owned())
            }
            _ => Err(invalid("export path component")),
        })
        .collect::<io::Result<Vec<_>>>()?;
    let (last, folders) = names
        .split_last()
        .ok_or_else(|| invalid("empty export filename"))?;
    // The explicitly chosen root is an ownership boundary. Existing roots
    // may resolve through a caller-selected alias; descendants may not.
    fs::create_dir_all(root)?;
    let mut folder = root.canonicalize()?;
    for part in folders {
        folder.push(part);
        match fs::symlink_metadata(&folder) {
            Ok(metadata) if metadata.is_dir() && !link(&metadata) => {}
            Ok(_) => return Err(invalid("export parent is not an ordinary folder")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&folder)?,
            Err(error) => return Err(error),
        }
    }
    let target = folder.join(last);
    match fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.is_file() && !link(&metadata) => {}
        Ok(_) => return Err(invalid("export target is not a regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let partial = Partial::unchecked(target)?;
    let mut output = partial.open()?;
    encode(&mut output)?;
    output.flush()?;
    output.sync_all()?;
    drop(output);
    partial.keep()
}

fn same_component(left: Component<'_>, right: Component<'_>) -> bool {
    #[cfg(windows)]
    {
        use std::path::Prefix;
        let equal = |a: &std::ffi::OsStr, b: &std::ffi::OsStr| {
            use std::os::windows::ffi::OsStrExt;
            let fold = |value: u16| {
                if (65..=90).contains(&value) {
                    value + 32
                } else {
                    value
                }
            };
            a.encode_wide().map(fold).eq(b.encode_wide().map(fold))
        };
        match (left, right) {
            (Component::Prefix(a), Component::Prefix(b)) => match (a.kind(), b.kind()) {
                (
                    Prefix::Disk(a) | Prefix::VerbatimDisk(a),
                    Prefix::Disk(b) | Prefix::VerbatimDisk(b),
                ) => a.eq_ignore_ascii_case(&b),
                (
                    Prefix::UNC(a, s) | Prefix::VerbatimUNC(a, s),
                    Prefix::UNC(b, t) | Prefix::VerbatimUNC(b, t),
                ) => equal(a, b) && equal(s, t),
                _ => false,
            },
            _ => equal(left.as_os_str(), right.as_os_str()),
        }
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "yuris-image-export-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn redirects_nested_outputs_and_preserves_cp932_pairs() {
        let game = Folder::new();
        let out = Folder::new();
        write(&game.0, &out.0, b"wallpapers/\x83\x5c.png", |file| {
            file.write_all(b"new image")
        })
        .unwrap();
        assert_eq!(
            fs::read(out.0.join("wallpapers/ソ.png")).unwrap(),
            b"new image"
        );
        assert_eq!(fs::read_dir(&game.0).unwrap().count(), 0);
    }

    #[test]
    fn failed_encoding_keeps_the_previous_file() {
        let game = Folder::new();
        let out = Folder::new();
        fs::write(out.0.join("previous.png"), b"previous").unwrap();
        assert!(
            write(&game.0, &out.0, b"previous.png", |file| {
                file.write_all(b"incomplete")?;
                Err(io::Error::other("injected encoder failure"))
            })
            .is_err()
        );
        assert_eq!(fs::read(out.0.join("previous.png")).unwrap(), b"previous");
        assert_eq!(fs::read_dir(&out.0).unwrap().count(), 1);
    }

    #[test]
    fn replacing_a_hard_link_does_not_change_the_linked_input() {
        let game = Folder::new();
        let out = Folder::new();
        fs::write(game.0.join("input.png"), b"read-only input").unwrap();
        fs::hard_link(game.0.join("input.png"), out.0.join("output.png")).unwrap();
        write(&game.0, &out.0, b"output.png", |file| {
            file.write_all(b"new output")
        })
        .unwrap();
        assert_eq!(
            fs::read(game.0.join("input.png")).unwrap(),
            b"read-only input"
        );
        assert_eq!(fs::read(out.0.join("output.png")).unwrap(), b"new output");
    }

    #[cfg(windows)]
    #[test]
    fn directory_junctions_cannot_redirect_an_export() {
        use std::os::windows::process::CommandExt;
        let game = Folder::new();
        let out = Folder::new();
        let outside = Folder::new();
        let junction = out.0.join("redirect");
        let result = std::process::Command::new("cmd.exe")
            .args(["/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&outside.0)
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let result = write(&game.0, &out.0, b"redirect/image.png", |_| {
            panic!("followed a junction")
        });
        // Remove only this test's verified junction, before either fixture drops.
        assert_eq!(junction.parent(), Some(out.0.as_path()));
        fs::remove_dir(&junction).unwrap();
        assert!(result.is_err());
        assert_eq!(fs::read_dir(&outside.0).unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn opaque_reparse_directories_are_rejected_before_following_the_tag() {
        // The offline Windows evidence harness supplies an owned opaque
        // reparse point. Unlike a junction, its std file type is a directory.
        let Some(root) = std::env::var_os("YURIS_TEST_EXPORT_REPARSE_ROOT") else {
            return;
        };
        let root = PathBuf::from(root);
        let metadata = fs::symlink_metadata(root.join("opaque")).unwrap();
        assert!(metadata.is_dir());
        assert!(!metadata.file_type().is_symlink());
        assert!(link(&metadata));
        let error = write(&root, &root, b"opaque/image.png", |_| {
            panic!("an opaque reparse point reached the encoder")
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(error.to_string(), "export parent is not an ordinary folder");
    }

    #[test]
    fn rejects_escapes_devices_and_invalid_paths_before_creating_outputs() {
        let game = Folder::new();
        let out = Folder::new();
        for name in [
            b"../outside.png".as_slice(),
            b"x/../../outside.png",
            b"NUL.png",
            b"folder/CON.png",
            b"bad.png ",
            b"C:relative.png",
            b"\\\\server\\share\\image.png",
            b"\x81",
            b"",
        ] {
            assert!(
                write(&game.0, &out.0, name, |_| panic!(
                    "invalid output reached encoder"
                ))
                .is_err(),
                "{name:?}"
            );
            assert_eq!(fs::read_dir(&out.0).unwrap().count(), 0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn accepts_absolute_game_paths_and_rejects_other_roots() {
        let game = Folder::new();
        let out = Folder::new();
        // Spell the script's name and the verbatim game folder alike. A
        // temporary folder may contain an 8.3 alias such as RUNNER~1 that
        // only canonicalization expands.
        let canonical_game = game.0.canonicalize().unwrap();
        let name = canonical_game
            .join("absolute.png")
            .to_string_lossy()
            .strip_prefix(r"\\?\")
            .unwrap()
            .to_ascii_uppercase();
        let (bytes, _, bad) = SHIFT_JIS.encode(&name);
        assert!(!bad);
        write(&canonical_game, &out.0, &bytes, |file| {
            file.write_all(b"absolute")
        })
        .unwrap();
        assert_eq!(fs::read(out.0.join("ABSOLUTE.PNG")).unwrap(), b"absolute");
        assert!(
            write(&game.0, &out.0, b"C:\\elsewhere\\image.png", |_| panic!(
                "escaped output"
            ))
            .is_err()
        );
    }
}
