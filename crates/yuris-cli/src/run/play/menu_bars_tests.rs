use super::*;
use crate::run::{Display, TextHost, layer, sound, text_font, ymv};
use std::collections::HashMap;
use yuris_core::vm::{Program, Stop};
use yuris_core::ybn::{Command, CommandArgument, Commands, Label, Labels, Script, Variables};

type Field = (u16, u8, Vec<u8>);
type Step = (u8, Vec<Field>);
const MENU: u8 = 0;
const WINDOW: u8 = 1;
const LET: u8 = 2;

fn token(kind: u8, bytes: &[u8]) -> Vec<u8> {
    [
        vec![kind],
        (bytes.len() as u16).to_le_bytes().to_vec(),
        bytes.to_vec(),
    ]
    .concat()
}

fn number(field: u16, value: i64) -> Field {
    (field, 1, token(b'L', &value.to_le_bytes()))
}

fn text(field: u16, value: &[u8]) -> Field {
    (field, 3, token(b'M', &[b"\"", value, b"\""].concat()))
}

fn reference(field: u16, slot: u16) -> Field {
    (
        field,
        3,
        token(b'H', &[vec![b'$'], slot.to_le_bytes().to_vec()].concat()),
    )
}

fn define(id: &[u8], name: &[u8], z: i64) -> Step {
    (MENU, vec![text(0, id), text(1, name), number(2, z)])
}

fn bind(index: i64, id: &[u8]) -> Step {
    let mut fields = vec![number(0, index), number(2, 0), text(3, id)];
    if index != 0 {
        fields.push(text(1, b"Hidden menu auxiliary"));
    }
    (WINDOW, fields)
}

fn run(steps: Vec<Step>) -> TextHost<Vec<u8>, Vec<u8>> {
    let (result, host) = run_result(steps);
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    host
}

fn run_result(
    mut steps: Vec<Step>,
) -> (
    std::result::Result<Stop, yuris_core::vm::Error>,
    TextHost<Vec<u8>, Vec<u8>>,
) {
    let definition = |name, fields: &[&'static [u8]]| Command {
        name,
        arguments: fields
            .iter()
            .map(|&name| CommandArgument {
                name,
                type_code: 0,
                flags: 0,
            })
            .collect(),
    };
    let tail = [0; 37 + 256];
    let commands = Commands {
        reserved: 0,
        commands: vec![
            definition(
                b"MENU",
                &[b"ID", b"NAME", b"Z", b"E", b"A", b"CHECK", b"CODE"],
            ),
            definition(
                b"WINDOW",
                &[b"NO", b"CAPTION", b"E", b"MENUID", b"FULLSCREEN"],
            ),
            definition(b"LET", &[b"", b""]),
            definition(b"END", &[]),
        ],
        trailing: &tail,
    };
    steps.push((3, vec![]));
    let count = steps.len() as u32;
    let (mut code, mut args, mut data) = (Vec::new(), Vec::new(), Vec::new());
    for (opcode, fields) in steps {
        code.extend([opcode, fields.len() as u8, 0, 0]);
        for (id, kind, payload) in fields {
            args.extend(id.to_le_bytes());
            args.extend([kind, 0]);
            args.extend((payload.len() as u32).to_le_bytes());
            args.extend((data.len() as u32).to_le_bytes());
            data.extend(payload);
        }
    }
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(555u32.to_le_bytes());
    for value in [
        count,
        code.len() as u32,
        args.len() as u32,
        data.len() as u32,
        count * 4,
        0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(code);
    bytes.extend(args);
    bytes.extend(data);
    bytes.resize(bytes.len() + count as usize * 4, 0);
    let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
    let labels = Labels {
        buckets: [0; 256],
        labels: vec![Label {
            name: b"SYSTEM_START",
            checksum: 0,
            instruction: 0,
            script_id: 1,
            if_depth: 0,
            loop_depth: 0,
        }],
    };
    let variables = Variables { variables: vec![] };
    let path = std::env::temp_dir().join(format!("yuris-menu-bars-{}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    let mut host = TextHost {
        oracle: None,
        stdout: Vec::new(),
        stderr: Vec::new(),
        trace: false,
        choices: None,
        choices_shown: 0,
        product_code: None,
        saves: None,
        assets: Assets::new(&path).unwrap(),
        fonts: text_font::FontState::new(BTreeMap::new()),
        layers: layer::Layers::default(),
        sound: sound::SoundHost::new(None),
        ymv: ymv::Global::default(),
        movie: crate::run::movie::MovieHost::default(),
        dimensions: (64, 48),
        display: Some(Display::Desktop(Box::new(
            Play::new(
                Options {
                    muted: true,
                    ..Options::default()
                },
                (64, 48),
                b"Hidden menu bar",
                false,
            )
            .unwrap(),
        ))),
        steps: 0,
        words: 0,
        commands: [false; 256],
        stubs: BTreeMap::new(),
    };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    (program.run(&mut host, Limits::default()), host)
}

fn menu(host: &TextHost<Vec<u8>, Vec<u8>>, index: usize) -> yuris_desktop::testing::MenuState {
    let Some(Display::Desktop(play)) = &host.display else {
        panic!("missing desktop")
    };
    yuris_desktop::testing::menu(&play.views[index].as_ref().unwrap().native).unwrap()
}

#[test]
fn menu_bar_uses_native_field_widths_separators_and_raw_child_presence() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        let mut visible = define(b"bar/visible", b"Visible", 1);
        visible
            .1
            .extend([number(3, -1), number(4, -1), number(5, 257), number(6, -1)]);
        let mut hidden = define(b"bar/hidden", b"Hidden", 2);
        hidden.1.push(number(3, 256));
        let mut disabled = define(b"bar/disabled", b"Disabled", 3);
        disabled.1.extend([
            number(4, 65536),
            number(5, 256),
            number(6, 0x1234_5678_9abc_def0),
        ]);
        let mut filtered = define(b"bar/filtered/item", b"Hidden child", 1);
        filtered.1.push(number(3, 0));
        let mut directory = define(b"bar/filtered/", b"Filtered", 5);
        directory.1.push(number(5, 2));
        let host = run(vec![
            define(b"bar/", b"Bar", 1),
            visible,
            hidden,
            disabled,
            define(b"bar/separator/", b"", 4),
            define(b"bar/separator/item", b"Suppressed child", 1),
            directory,
            filtered,
            bind(0, b"bar/"),
        ]);
        let state = menu(&host, 0);
        assert!(state.valid, "{state:?}");
        assert_eq!(state.items.len(), 4);
        assert_eq!(
            (
                &*state.items[0].name,
                state.items[0].state,
                state.items[0].code
            ),
            ("Visible", 8, u32::MAX)
        );
        assert_eq!(
            (
                &*state.items[1].name,
                state.items[1].state,
                state.items[1].code
            ),
            ("Disabled", 3, 0x9abc_def0)
        );
        assert_eq!((state.items[2].kind, state.items[2].state), (0x800, 3));
        assert!(state.items[2].children.is_none());
        assert!(state.items[3].children.as_ref().unwrap().is_empty());
        assert_eq!(state.items[3].state, 0);
    });
}

#[test]
fn menu_definition_changes_reach_the_bar_only_after_an_explicit_rebind() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        for rebind in [false, true] {
            let mut steps = vec![
                define(b"bar/", b"Bar", 1),
                define(b"bar/item", b"Before", 1),
                bind(0, b"bar/"),
                (MENU, vec![text(0, b"bar/item"), text(1, b"After")]),
            ];
            if rebind {
                steps.push(bind(0, b"bar/"));
            }
            let host = run(steps);
            let state = menu(&host, 0);
            assert!(state.valid, "{state:?}");
            assert_eq!(state.items[0].name, if rebind { "After" } else { "Before" });
        }
    });
}

#[test]
fn rebinding_another_window_replaces_the_shared_bank_and_empty_detaches_the_target() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        for detach in [false, true] {
            let mut steps = vec![
                define(b"a/", b"A", 1),
                define(b"a/item", b"First", 1),
                define(b"b/", b"B", 2),
                define(b"b/item", b"Second", 1),
                bind(0, b"a/"),
                bind(1, b"b/"),
            ];
            if detach {
                steps.push(bind(1, b""));
            }
            let host = run(steps);
            let first = menu(&host, 0);
            let second = menu(&host, 1);
            assert_ne!(first.handle, 0, "{first:?}");
            assert!(!first.valid, "{first:?}");
            if detach {
                assert_eq!(second.handle, 0);
            } else {
                assert!(second.valid, "{second:?}");
                assert_eq!(second.items[0].name, "Second");
            }
        }
    });
}

#[test]
fn menu_rebuild_uses_the_stored_canonical_id_and_current_definitions() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        let host = run(vec![
            define(b"bar/", b"Bar", 1),
            define(b"bar/item", b"Before", 1),
            bind(0, b"bar/"),
            (WINDOW, vec![number(0, 0), number(2, 0), number(4, 1)]),
            (LET, vec![reference(0, 131), text(1, b"Different")]),
            (MENU, vec![text(0, b":M0/bar/item"), text(1, b"After")]),
            (WINDOW, vec![number(0, 0), number(2, 0), number(4, 0)]),
        ]);
        let state = menu(&host, 0);
        assert!(state.valid, "{state:?}");
        assert_eq!(state.items[0].name, "After");
    });
}

#[test]
fn fullscreen_menu_binding_uses_the_main_window_then_restores_its_association() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        for restore in [false, true] {
            let mut steps = vec![
                define(b"a/", b"A", 1),
                define(b"a/item", b"First", 1),
                define(b"b/", b"B", 2),
                define(b"b/item", b"Second", 1),
                bind(0, b"a/"),
                (WINDOW, vec![number(0, 0), number(2, 0), number(4, 1)]),
                bind(1, b"b/"),
            ];
            if restore {
                steps.push((WINDOW, vec![number(0, 0), number(2, 0), number(4, 0)]));
            }
            let host = run(steps);
            let main = menu(&host, 0);
            assert!(main.valid, "{main:?}");
            assert_eq!(main.items[0].name, if restore { "First" } else { "Second" });
            assert_eq!(menu(&host, 1).handle, 0);
        }
    });
}

#[test]
fn menu_bank_counts_builder_calls_and_preserves_the_failed_attachment() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        for directories in [0, 126, 127] {
            let mut steps = vec![
                define(b"initial/", b"Initial", 1),
                define(b"initial/item", b"Before", 1),
                define(b"bar/", b"Bar", 2),
            ];
            for index in 0..if directories == 0 { 130 } else { directories } {
                let id = format!("bar/item{index:03}");
                if directories != 0 {
                    steps.push(define(format!("{id}/").as_bytes(), b"Directory", index + 1));
                    steps.push(define(format!("{id}/child").as_bytes(), b"Child", 1));
                } else {
                    steps.push(define(id.as_bytes(), b"Leaf", index + 1));
                }
            }
            steps.extend([bind(0, b"initial/"), bind(0, b"bar/")]);
            let host = run(steps);
            let state = menu(&host, 0);
            assert_ne!(state.handle, 0, "{state:?}");
            if directories == 127 {
                assert!(!state.valid, "{state:?}");
            } else {
                assert!(state.valid, "{state:?}");
                assert_eq!(state.items.len(), if directories == 0 { 130 } else { 126 });
            }
        }
    });
}

#[test]
fn menu_binding_uses_any_identity_in_order_and_the_last_menu_id_operand() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        for directory_first in [false, true] {
            let mut association = bind(0, b"missing");
            association.1.push(text(3, b"bar/same/"));
            let host = run(vec![
                define(b"bar/", b"Bar", 1),
                define(b"bar/same", b"Leaf", if directory_first { 2 } else { 1 }),
                define(
                    b"bar/same/",
                    b"Directory",
                    if directory_first { 1 } else { 2 },
                ),
                define(b"bar/same/child", b"Child", 1),
                association,
            ]);
            let state = menu(&host, 0);
            assert!(state.valid, "{state:?}");
            assert_eq!(state.items.len(), usize::from(directory_first));
            if directory_first {
                assert_eq!(state.items[0].name, "Child");
            }
        }
    });
}

#[test]
fn a_missing_menu_keeps_the_previous_snapshot() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        let (result, host) = run_result(vec![
            define(b"bar/", b"Bar", 1),
            define(b"bar/item", b"Before", 1),
            bind(0, b"bar/"),
            bind(0, b"missing"),
        ]);
        assert!(result.is_err(), "{result:?}");
        let state = menu(&host, 0);
        assert!(state.valid, "{state:?}");
        assert_eq!(state.items[0].name, "Before");
    });
}
