use super::super::c3::{Fixture, integer, string};
use super::super::{Temp, fs, success};
use super::{fixture, flush, load, scalar, set, stage};

const VERSIONS: [u32; 4] = [290, 481, 500, 555];

fn exists(vm: &mut Fixture, field: &'static str, path: &str) {
    vm.emit(
        "FILEINFO",
        &[
            (field, string(path)),
            ("EXIST", integer(1)),
            ("LET", scalar()),
        ],
    );
    vm.emit("_", &[("", scalar())]);
}

fn saved(vm: &mut Fixture, value: i64, name: &str) {
    set(vm, value);
    stage(vm, 1);
    flush(vm, name);
}

fn read(vm: &mut Fixture, name: &str) {
    set(vm, -1);
    load(vm, name, 1);
    vm.emit("_", &[("", scalar())]);
}

fn stubs(stderr: &[u8]) -> usize {
    String::from_utf8_lossy(stderr)
        .lines()
        .find_map(|line| line.strip_prefix("stubbed FILEACT: "))
        .map_or(0, |count| count.parse().unwrap())
}

#[test]
fn delete_removes_a_save_named_in_the_scripts_spelling() {
    for version in VERSIONS {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        saved(&mut vm, 7, "victim.sd");
        exists(&mut vm, "FILE", "save/victim.sd");
        // Presence selects the operation; the engine lowers the name and
        // turns its slashes around before DeleteFileA.
        vm.emit(
            "FILEACT",
            &[("FILE", string("SAVE/Victim.SD")), ("DELETE", integer(0))],
        );
        exists(&mut vm, "FILE", "save/victim.sd");
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "1\n0\n",
            "version {version}"
        );
        assert!(!folder.0.join("save/victim.sd").exists());
    }
}

#[test]
fn copy_replaces_the_destination_save() {
    for version in VERSIONS {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        saved(&mut vm, 41, "source.sd");
        saved(&mut vm, 5, "target.sd");
        vm.emit(
            "FILEACT",
            &[
                ("COPY", integer(1)),
                ("FILE", string("save/source.sd")),
                ("FILE2", string("Save\\TARGET.sd")),
            ],
        );
        read(&mut vm, "target.sd");
        read(&mut vm, "source.sd");
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "41\n41\n",
            "version {version}"
        );
    }
}

#[test]
fn version_247_copies_a_save_and_never_deletes_one() {
    let folder = Temp::new();
    let mut vm = fixture(&folder);
    saved(&mut vm, 41, "source.sd");
    vm.emit(
        "FILEACT",
        &[
            ("COPY", integer(1)),
            ("DELETE", integer(1)),
            ("FILE", string("save/source.sd")),
            ("FILE2", string("save/copy.sd")),
        ],
    );
    exists(&mut vm, "FILE", "save/source.sd");
    read(&mut vm, "copy.sd");
    assert_eq!(success(vm.execute_version(247, false).0), "1\n41\n");
}

#[test]
fn one_command_copies_before_it_deletes_the_source() {
    for version in VERSIONS {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        saved(&mut vm, 23, "moved.sd");
        saved(&mut vm, 23, "reference.sd");
        vm.emit(
            "FILEACT",
            &[
                ("DELETE", integer(1)),
                ("COPY", integer(1)),
                ("FILE", string("save/moved.sd")),
                ("FILE2", string("save/kept.sd")),
            ],
        );
        exists(&mut vm, "FILE", "save/moved.sd");
        exists(&mut vm, "FILE", "save/kept.sd");
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "0\n1\n",
            "version {version}"
        );
        assert_eq!(
            fs::read(folder.0.join("save/kept.sd")).unwrap(),
            fs::read(folder.0.join("save/reference.sd")).unwrap()
        );
    }
}

#[test]
fn create_makes_the_save_folder_before_the_first_save() {
    for version in VERSIONS {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        exists(&mut vm, "FOLDER", "save");
        vm.emit(
            "FILEACT",
            &[("CREATE", integer(1)), ("FOLDER", string("SAVE"))],
        );
        exists(&mut vm, "FOLDER", "save");
        assert_eq!(
            success(vm.execute_version(version, false).0),
            "0\n1\n",
            "version {version}"
        );
        assert!(folder.0.join("save").is_dir());
    }
}

#[test]
fn caches_and_bare_paths_finish_without_a_stub() {
    for version in VERSIONS {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        // Both only fill a resource cache; reads give the same bytes without it.
        vm.emit(
            "FILEACT",
            &[("FILE", string("cg/title")), ("CGCASH", integer(1))],
        );
        vm.emit(
            "FILEACT",
            &[("SOUNDCASH", integer(1)), ("FILE", string("se/click"))],
        );
        vm.emit("FILEACT", &[("FILE", string("save/none.sd"))]);
        let (output, _) = vm.execute_version(version, false);
        assert!(output.status.success(), "version {version}");
        assert_eq!(stubs(&output.stderr), 0, "version {version}");
    }
}

#[test]
fn other_paths_exports_and_programs_stay_undone() {
    for version in VERSIONS {
        let folder = Temp::new();
        let mut vm = fixture(&folder);
        vm.assets.push(("readme.txt".into(), b"game file".to_vec()));
        saved(&mut vm, 9, "kept.sd");
        vm.emit(
            "FILEACT",
            &[("FILE", string("readme.txt")), ("DELETE", integer(1))],
        );
        // The copy leaves the save folder, so the delete after it must wait.
        vm.emit(
            "FILEACT",
            &[
                ("COPY", integer(1)),
                ("DELETE", integer(1)),
                ("FILE", string("save/kept.sd")),
                ("FILE2", string("kept.sd")),
            ],
        );
        vm.emit(
            "FILEACT",
            &[("CREATE", integer(1)), ("FOLDER", string("save/nested"))],
        );
        // A missing export node ends the command without an unsupported
        // effect. The DELETE after it must not run.
        vm.emit(
            "FILEACT",
            &[
                ("ID", string("missing")),
                ("PNG", integer(1)),
                ("FILE", string("save/kept.sd")),
                ("DELETE", integer(1)),
            ],
        );
        // The file operations come first; the program is never started.
        vm.emit(
            "FILEACT",
            &[
                ("EXEC", integer(1)),
                ("DELETE", integer(1)),
                ("FILE", string("save/gone.sd")),
                ("PARAM", string("unused")),
            ],
        );
        saved(&mut vm, 1, "gone.sd");
        vm.emit(
            "FILEACT",
            &[
                ("EXEC2", integer(1)),
                ("DELETE", integer(1)),
                ("FILE", string("save/gone.sd")),
            ],
        );
        exists(&mut vm, "FILE", "save/kept.sd");
        exists(&mut vm, "FILE", "save/gone.sd");
        let (output, _) = vm.execute_version(version, false);
        assert_eq!(
            success(output.clone()),
            "1\n0\n",
            "version {version}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(stubs(&output.stderr), 5, "version {version}");
        assert_eq!(fs::read(folder.0.join("readme.txt")).unwrap(), b"game file");
        assert!(!folder.0.join("kept.sd").exists());
        assert!(!folder.0.join("save/nested").exists());
    }
}

#[test]
fn title_menu_pages_and_folders_stay_stubs_without_a_window() {
    // The shapes of Drapri `ES.STARTWEB` (mode 0 and 1) and eroge
    // `es.SceneTitle.Web`, plus a folder in the game. Only a player's window
    // opens them, so a text run keeps its output and counts four stubs.
    let page = "http://www.example.net/Form?A=1";
    for version in [290, 481, 500, 555] {
        let run = |exec: bool| {
            let folder = Temp::new();
            let mut vm = fixture(&folder);
            if exec {
                for (file, param) in [
                    ("IExplore", Some(page)),
                    (
                        "C:/Program Files/Internet Explorer/iexplore.exe",
                        Some(page),
                    ),
                    (page, None),
                    (".", None),
                ] {
                    let mut fields = vec![("EXEC", integer(1)), ("FILE", string(file))];
                    fields.extend(param.map(|param| ("PARAM", string(param))));
                    vm.emit("FILEACT", &fields);
                }
            }
            exists(&mut vm, "FOLDER", "save");
            vm.execute_version(version, false).0
        };
        let (quiet, opened) = (run(false), run(true));
        assert_eq!(stubs(&quiet.stderr), 0, "version {version}");
        assert_eq!(stubs(&opened.stderr), 4, "version {version}");
        assert_eq!(success(opened), success(quiet), "version {version}");
    }
}
