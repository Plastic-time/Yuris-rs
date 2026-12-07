//! Opens the FILEACT EXEC targets that the VM hands on, in desktop play.

use std::io::{self, Write};
use std::path::PathBuf;

use encoding_rs::SHIFT_JIS;
use yuris_core::vm::FileAction;
use yuris_desktop::{ShellTarget, Window};

use super::Display;
use super::assets::{self, Assets};
use super::save::Files;

/// The window that owns what FILEACT opens, as the engine's main window does,
/// if this output opens anything. Only desktop play does. Other outputs keep
/// the stub, so their results do not depend on the shell. Play without its
/// main window opens unowned.
pub(super) fn owner(display: Option<&Display>) -> Option<Option<&Window>> {
    match display? {
        Display::Desktop(play) => Some(play.main_window()),
        Display::Capture(_) => None,
    }
}

/// True when the action is complete. A page opens as the engine spells it. A
/// path opens only when it names a folder inside the game folder or the
/// save folder, after links and `..` are resolved. A shell failure leaves
/// the stub and a diagnostic line; the script goes on either way.
pub(super) fn open(
    assets: &Assets,
    saves: Option<&Files>,
    action: FileAction<'_>,
    shell: impl FnOnce(ShellTarget<'_>) -> io::Result<()>,
    diagnostics: &mut impl Write,
) -> io::Result<bool> {
    let opened = match action {
        // The VM only passes printable ASCII pages.
        FileAction::OpenUrl(url) => match std::str::from_utf8(url) {
            Ok(url) => shell(ShellTarget::Url(url)),
            Err(_) => return Ok(false),
        },
        FileAction::OpenFolder(path) => match folder(assets, saves, path) {
            Some(folder) => shell(ShellTarget::Folder(&folder)),
            None => return Ok(false),
        },
        _ => return Ok(false),
    };
    if let Err(error) = opened {
        writeln!(diagnostics, "FILEACT shell diagnostic: {error}")?;
        return Ok(false);
    }
    Ok(true)
}

/// The folder a CP932 path names, if it lies inside the game folder or the
/// folder that holds the saves in this run.
fn folder(assets: &Assets, saves: Option<&Files>, path: &[u8]) -> Option<PathBuf> {
    let game = assets.root();
    let kept = saves.and_then(|saves| saves.root().ok());
    // A path in the engine's save folder leads where the saves are kept, as
    // for the other FILEACT steps. Other paths start from the game folder,
    // the engine's working folder.
    let (base, rest) = match (kept, saves.and_then(|saves| saves.below(path))) {
        (Some(kept), Some(rest)) => (kept, rest),
        _ => (game, path),
    };
    let rest = SHIFT_JIS.decode_without_bom_handling_and_without_replacement(rest)?;
    let path = base.join(&*rest);
    let folder = assets::inside(game, &path)
        .or_else(|| assets::inside(&kept?.canonicalize().ok()?, &path))?;
    let shell = shell_path(folder.clone());
    // The shell reads the path the Win32 way, which drops a trailing dot or
    // space from a name. Hand on only a path that still names this folder.
    (folder.is_dir() && shell.canonicalize().ok()? == folder).then_some(shell)
}

/// The shell does not take every extended-length path that `canonicalize`
/// returns on Windows.
fn shell_path(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{unc}").into();
    }
    match text.strip_prefix(r"\\?\") {
        Some(drive) if drive.as_bytes().get(1) == Some(&b':') => drive.into(),
        _ => path,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicU32, Ordering};

    use yuris_core::vm::FileAction;
    use yuris_desktop::ShellTarget;

    use super::super::render::Capture;
    use super::{Assets, Display, Files};

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "yuris-shell-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(path.join("game").join("save")).unwrap();
            fs::create_dir_all(path.join("game").join("日本")).unwrap();
            fs::create_dir_all(path.join("outside")).unwrap();
            fs::write(path.join("game").join("readme.txt"), b"").unwrap();
            Self(path)
        }

        fn game(&self) -> PathBuf {
            self.0.join("game")
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// What the fake shell received, or None when it was not asked.
    fn opened(game: &Path, action: FileAction<'_>) -> (bool, Option<String>) {
        opened_with(game, None, action)
    }

    fn opened_with(
        game: &Path,
        saves: Option<&Files>,
        action: FileAction<'_>,
    ) -> (bool, Option<String>) {
        let seen = RefCell::new(None);
        let game = Assets::new(game).unwrap();
        let mut diagnostics = Vec::new();
        let shell = |target: ShellTarget<'_>| {
            *seen.borrow_mut() = Some(match target {
                ShellTarget::Url(url) => format!("url {url}"),
                ShellTarget::Folder(folder) => format!("folder {}", folder.display()),
            });
            Ok(())
        };
        let done = super::open(&game, saves, action, shell, &mut diagnostics).unwrap();
        assert!(diagnostics.is_empty());
        (done, seen.into_inner())
    }

    /// A folder as the shell should get it, without the extended prefix.
    fn plain(path: &Path) -> String {
        let path = path.canonicalize().unwrap();
        path.to_str()
            .unwrap()
            .strip_prefix(r"\\?\")
            .unwrap()
            .to_owned()
    }

    fn shown(path: &Path) -> String {
        format!("folder {}", plain(path))
    }

    #[test]
    fn only_desktop_play_opens_pages_and_folders() {
        assert!(super::owner(None).is_none());
        let capture = Display::Capture(Box::new(Capture::oracle((64, 48)).unwrap()));
        assert!(super::owner(Some(&capture)).is_none());
    }

    #[test]
    fn the_shell_gets_paths_without_the_extended_prefix() {
        for (path, shell) in [
            (r"\\?\C:\Game\save", r"C:\Game\save"),
            (r"\\?\UNC\server\share\save", r"\\server\share\save"),
            // Neither a drive nor a share; the shell gets it as it is.
            (r"\\?\Volume{0}\save", r"\\?\Volume{0}\save"),
            (r"C:\Game\save", r"C:\Game\save"),
        ] {
            assert_eq!(super::shell_path(path.into()), PathBuf::from(shell));
        }
    }

    #[test]
    fn pages_open_as_spelled_and_folders_only_inside_the_game() {
        let fixture = Folder::new();
        let game = fixture.game();
        assert_eq!(
            opened(&game, FileAction::OpenUrl(br"https:\\example.com\Form\")),
            (true, Some(r"url https:\\example.com\Form\".to_string()))
        );
        let absolute = plain(&game.join("save"));
        for (path, name) in [
            (b"save".as_slice(), "save"),
            (br"save\", "save"),
            (br".\save\..\save", "save"),
            (b"\x93\xfa\x96\x7b\\", "日本"),
            (b".", ""),
            (absolute.as_bytes(), "save"),
        ] {
            assert_eq!(
                opened(&game, FileAction::OpenFolder(path)),
                (true, Some(shown(&game.join(name)))),
                "{}",
                String::from_utf8_lossy(path)
            );
        }
    }

    #[test]
    fn files_missing_folders_and_paths_outside_the_game_stay_closed() {
        let fixture = Folder::new();
        let game = fixture.game();
        let outside = plain(&fixture.0.join("outside"));
        for path in [
            b"readme.txt".as_slice(),
            b"missing",
            b"..",
            br"..\outside",
            br"save\..\..\outside",
            outside.as_bytes(),
            // Not CP932.
            b"save\x82",
        ] {
            assert_eq!(
                opened(&game, FileAction::OpenFolder(path)),
                (false, None),
                "{}",
                String::from_utf8_lossy(path)
            );
        }
        // Only the two shell actions open anything, and a page only as text.
        assert_eq!(
            opened(&game, FileAction::CreateFolder(br"save\")),
            (false, None)
        );
        assert_eq!(
            opened(&game, FileAction::OpenUrl(b"https://example.com/\x82")),
            (false, None)
        );
    }

    #[test]
    fn the_save_folder_opens_where_the_saves_are_kept() {
        let fixture = Folder::new();
        let game = fixture.game();
        // As with YURIS_SAVE_DIR or an engine that keeps saves in AppData.
        let kept = fixture.0.join("kept");
        fs::create_dir_all(kept.join("sub")).unwrap();
        let saves = Files::for_run(&game, Some(481), true, Some(kept.clone()))
            .unwrap()
            .unwrap();
        let absolute = plain(&kept.join("sub"));
        for (path, folder) in [
            (b"save".as_slice(), Some(shown(&kept))),
            (br"Save\SUB\", Some(shown(&kept.join("sub")))),
            (absolute.as_bytes(), Some(shown(&kept.join("sub")))),
            (br"save\..\game", Some(shown(&game))),
            (br"save\..", None),
            (br"save\..\outside", None),
            (b"sub", None),
        ] {
            assert_eq!(
                opened_with(&game, Some(&saves), FileAction::OpenFolder(path)),
                (folder.is_some(), folder),
                "{}",
                String::from_utf8_lossy(path)
            );
        }
    }

    #[test]
    fn a_folder_the_shell_would_read_as_a_file_stays_closed() {
        let fixture = Folder::new();
        let game = fixture.game();
        // Only an extended-length path keeps a trailing dot or space. The
        // shell drops it and would find the program next to the folder.
        let root = game.canonicalize().unwrap();
        for (folder, file) in [("x.exe.", "x.exe"), ("y.exe ", "y.exe")] {
            fs::create_dir(root.join(folder)).unwrap();
            fs::write(root.join(file), b"").unwrap();
            assert_eq!(
                opened(&game, FileAction::OpenFolder(folder.as_bytes())),
                (false, None),
                "{folder:?}"
            );
        }
    }

    #[test]
    fn a_link_out_of_the_game_folder_stays_closed() {
        let fixture = Folder::new();
        let game = fixture.game();
        let target = fixture.0.join("outside");
        // Any user may make a junction. Without CREATE_NO_WINDOW, cmd opens
        // a console window when the test host has none.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(game.join("junction"))
            .arg(&target)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .unwrap();
        if made.status.success() {
            assert_eq!(
                opened(&game, FileAction::OpenFolder(b"junction")),
                (false, None)
            );
        } else {
            // A junction needs NTFS. Any other failure would hide the check.
            let system = yuris_desktop::testing::file_system(&game).unwrap();
            assert_ne!(system, "NTFS", "mklink failed: {made:?}");
            eprintln!("skipped junction check on {system}: {made:?}");
        }
        match std::os::windows::fs::symlink_dir(&target, game.join("link")) {
            Ok(()) => assert_eq!(
                opened(&game, FileAction::OpenFolder(b"link")),
                (false, None)
            ),
            // A symbolic link needs Developer Mode or elevation. Windows
            // reports ERROR_PRIVILEGE_NOT_HELD without them.
            Err(error) if error.raw_os_error() == Some(1314) => {
                eprintln!("skipped symbolic link check: {error}")
            }
            // As for the junction, only another file system may refuse it.
            Err(error) => {
                let system = yuris_desktop::testing::file_system(&game).unwrap();
                assert_ne!(system, "NTFS", "symbolic link failed: {error}");
                eprintln!("skipped symbolic link check on {system}: {error}");
            }
        }
    }

    #[test]
    fn a_shell_failure_leaves_the_stub_and_says_why() {
        let fixture = Folder::new();
        let game = Assets::new(&fixture.game()).unwrap();
        let mut diagnostics = Vec::new();
        let done = super::open(
            &game,
            None,
            FileAction::OpenFolder(b"save"),
            |_| Err(std::io::Error::other("ShellExecuteW returned 2")),
            &mut diagnostics,
        )
        .unwrap();
        assert!(!done);
        assert_eq!(
            String::from_utf8(diagnostics).unwrap(),
            "FILEACT shell diagnostic: ShellExecuteW returned 2\n"
        );
    }
}
