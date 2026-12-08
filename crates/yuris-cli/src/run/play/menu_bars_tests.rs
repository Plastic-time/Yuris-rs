use super::*;
use crate::run::{Display, TextHost, layer, sound, text_font, ymv};
use std::collections::HashMap;
use yuris_core::vm::{Host, Program, Stop};
use yuris_core::ybn::{Command, CommandArgument, Commands, Label, Labels, Script, Variables};

type Field = (u16, u8, Vec<u8>);
type Step = (u8, Vec<Field>);
const MENU: u8 = 0;
const WINDOW: u8 = 1;
const LET: u8 = 2;
const ACT: u8 = 4;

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
    steps: Vec<Step>,
) -> (
    std::result::Result<Stop, yuris_core::vm::Error>,
    TextHost<Vec<u8>, Vec<u8>>,
) {
    run_version_result(555, steps)
}

fn run_version(version: u32, steps: Vec<Step>) -> TextHost<Vec<u8>, Vec<u8>> {
    let (result, host) = run_version_result(version, steps);
    assert!(matches!(result, Ok(Stop::End)), "{version}: {result:?}");
    host
}

/// Encodes one script in the version's own layout. 247 and 290 store each
/// argument descriptor inline after its instruction.
pub(super) fn script_bytes(version: u32, steps: Vec<(u8, Vec<Field>)>) -> Vec<u8> {
    let count = steps.len() as u32;
    let inline = matches!(version, 247 | 290);
    let (mut code, mut args, mut data) = (Vec::new(), Vec::new(), Vec::new());
    for (opcode, fields) in steps {
        code.extend([opcode, fields.len() as u8]);
        code.extend(if inline { [0; 4].as_slice() } else { &[0; 2] });
        let descriptors = if inline { &mut code } else { &mut args };
        for (id, kind, payload) in fields {
            descriptors.extend(id.to_le_bytes());
            descriptors.extend([kind, 0]);
            descriptors.extend((payload.len() as u32).to_le_bytes());
            descriptors.extend((data.len() as u32).to_le_bytes());
            data.extend(payload);
        }
    }
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(version.to_le_bytes());
    if inline {
        for value in [code.len() as u32, data.len() as u32, 32 + code.len() as u32] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.resize(32, 0);
        bytes.extend(code);
        bytes.extend(data);
        return bytes;
    }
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
    bytes
}

fn run_version_result(
    version: u32,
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
            definition(b"MENUACT", &[b"ID", b"CONTEXT"]),
        ],
        trailing: &tail,
    };
    steps.push((3, vec![]));
    let bytes = script_bytes(version, steps);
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
        processors: 1,
        scan: None,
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
                version,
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
    if let Some(Display::Desktop(play)) = &host.display {
        yuris_desktop::testing::popup_input(
            &play.views[0].as_ref().unwrap().native,
            (1003, -1007),
            0,
        );
    }
    (program.run(&mut host, Limits::default()), host)
}

fn menu(host: &TextHost<Vec<u8>, Vec<u8>>, index: usize) -> yuris_desktop::testing::MenuState {
    let Some(Display::Desktop(play)) = &host.display else {
        panic!("missing desktop")
    };
    yuris_desktop::testing::menu(&play.views[index].as_ref().unwrap().native).unwrap()
}

fn popup_request(id: &[u8], context: i64) -> Step {
    (ACT, vec![text(0, id), number(1, context)])
}

fn desktop(host: &mut TextHost<Vec<u8>, Vec<u8>>) -> &mut Play {
    let Some(Display::Desktop(play)) = &mut host.display else {
        panic!("missing desktop")
    };
    play
}

#[test]
fn menu_popup_keeps_its_snapshot_and_separate_bank_until_the_frame_tail() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        let mut host = run(vec![
            define(b"bar/", b"Bar", 1),
            define(b"bar/item", b"Bar item", 1),
            bind(0, b"bar/"),
            define(b"popup/", b"Popup", 2),
            define(b"popup/item", b"First", 1),
            popup_request(b"popup/", 1),
            define(b"popup/item", b"Changed", 1),
            popup_request(b"popup/", 0),
            popup_request(b"missing/", 1),
        ]);
        assert!(!host.stubs.contains_key(b"MENUACT".as_slice()));
        let play = desktop(&mut host);
        assert_eq!(play.popup_point, Some((1003, -1007)));
        let popup = yuris_desktop::testing::menu_bank(&play.popup_bank).unwrap();
        assert!(popup.valid);
        assert_eq!(popup.items[0].name, "MENUSET");
        assert_eq!(popup.items[0].code, 1);
        assert_eq!(popup.items[0].children.as_ref().unwrap()[0].name, "First");
        let main = &play.views[0].as_ref().unwrap().native;
        let bar = yuris_desktop::testing::menu(main).unwrap();
        assert!(bar.valid && bar.handle != popup.handle);
        assert_eq!(bar.items[0].name, "Bar item");
        assert!(yuris_desktop::testing::take_popup_calls(main).is_empty());
    });
}

#[test]
fn menu_popup_replaces_the_pending_snapshot_on_each_valid_request() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        let mut host = run(vec![
            define(b"popup/", b"Popup", 1),
            define(b"popup/item", b"First", 1),
            popup_request(b"popup/", 1),
            define(b"popup/item", b"Second", 1),
            popup_request(b"popup/", 1),
        ]);
        let play = desktop(&mut host);
        assert_eq!(play.popup_point, Some((1003, -1007)));
        let popup = yuris_desktop::testing::menu_bank(&play.popup_bank).unwrap();
        assert_eq!(popup.items[0].children.as_ref().unwrap()[0].name, "Second");
    });
}

#[test]
fn menu_popup_posts_selected_and_cancelled_commands_after_the_modal_result() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        for command in [0, 0xabcd_9876] {
            let mut host = run(vec![
                define(b"popup/", b"Popup", 1),
                define(b"popup/item", b"Item", 1),
                popup_request(b"popup/", 1),
            ]);
            let play = desktop(&mut host);
            let slot = play.menu_command_slot();
            slot.set(777);
            yuris_desktop::testing::popup_input(
                &play.views[0].as_ref().unwrap().native,
                (9, 11),
                command,
            );
            play.finish_menu().unwrap();
            assert!(play.popup_point.is_none());
            let main = &play.views[0].as_ref().unwrap().native;
            let calls = yuris_desktop::testing::take_popup_calls(main);
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].point, (1003, -1007));
            assert_eq!(calls[0].command, command);
            assert_eq!(
                slot.get(),
                777,
                "the result must be posted, not stored synchronously"
            );
            assert!(yuris_desktop::messages());
            assert_eq!(slot.get(), i64::from(command as u16));
            slot.set(888);
            play.finish_menu().unwrap();
            assert!(yuris_desktop::messages());
            assert_eq!(slot.get(), 888);
            assert!(
                yuris_desktop::testing::take_popup_calls(&play.views[0].as_ref().unwrap().native)
                    .is_empty()
            );
        }
    });
}

#[test]
fn menu_popup_frame_tail_follows_presentation_and_precedes_the_next_input() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        let mut host = run(vec![
            define(b"popup/", b"Popup", 1),
            define(b"popup/item", b"Item", 1),
            popup_request(b"popup/", 1),
        ]);
        let play = desktop(&mut host);
        play.menu_command_slot().set(777);
        play.graphics.size = (80, 60);
        play.views[0].as_ref().unwrap().native.show(true);
        play.clock = FrameClock::new(Instant::now());
        play.dirty = true;
        assert!(play.next_frame().unwrap().is_some());
        let calls =
            yuris_desktop::testing::take_popup_calls(&play.views[0].as_ref().unwrap().native);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].presented_size, Some((80, 60)));
        assert_eq!(play.menu_command_slot().get(), 0);
        assert!(play.popup_point.is_none());
    });
}

#[test]
fn menu_popup_accepts_partial_snapshots_without_recapturing_the_pointer() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        let mut host = run(vec![]);
        host.menu_popup(yuris_core::vm::MenuSnapshot {
            items: vec![yuris_core::vm::MenuItem {
                name: b"Partial".to_vec(),
                enabled: true,
                checked: false,
                code: 5,
                children: Some(vec![]),
            }],
            complete: false,
        })
        .unwrap();
        let play = desktop(&mut host);
        assert_eq!(play.popup_point, Some((1003, -1007)));
        yuris_desktop::testing::popup_input(&play.views[0].as_ref().unwrap().native, (200, 300), 0);
        let popup = yuris_desktop::testing::menu_bank(&play.popup_bank).unwrap();
        assert!(popup.valid);
        assert_eq!(popup.items[0].children.as_ref().unwrap()[0].name, "Partial");
        play.finish_menu().unwrap();
        let calls =
            yuris_desktop::testing::take_popup_calls(&play.views[0].as_ref().unwrap().native);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].point, (1003, -1007));
    });
}

fn popup_after_message_repaint(fullscreen: bool) {
    yuris_desktop::testing::on_hidden_desktop(move || {
        let mut host = run(vec![]);
        let expected = {
            let play = desktop(&mut host);
            let window = &mut play.views[0].as_mut().unwrap().native;
            window.show(true);
            window
                .present((100, 100), &[255, 0, 0, 255].repeat(100 * 100))
                .unwrap();
            if fullscreen {
                window.set_fullscreen(true).unwrap();
            } else {
                window.toggle_maximize().unwrap();
            }
            assert!(yuris_desktop::messages());
            assert!(window.fullscreen() || window.maximized());
            let client = window.client_size().unwrap();
            let first_red = || {
                let x = (0..client.0)
                    .find(|&x| {
                        yuris_desktop::testing::client_pixel(window, (x, client.1 / 2)).unwrap()
                            == 255
                    })
                    .unwrap();
                let y = (0..client.1)
                    .find(|&y| {
                        yuris_desktop::testing::client_pixel(window, (client.0 / 2, y)).unwrap()
                            == 255
                    })
                    .unwrap();
                (x, y)
            };
            let mut offset = first_red();
            if offset == (0, 0) {
                window
                    .present((100, 50), &[255, 0, 0, 255].repeat(100 * 50))
                    .unwrap();
                offset = first_red();
            }
            assert_ne!(
                offset,
                (0, 0),
                "the real client must contain a letterbox margin"
            );
            (1003 - offset.0, -1007 - offset.1)
        };
        host.menu_popup(yuris_core::vm::MenuSnapshot {
            items: vec![],
            complete: true,
        })
        .unwrap();
        assert_eq!(desktop(&mut host).popup_point, Some(expected));
    });
}

#[test]
fn menu_popup_observes_a_maximize_repaint_without_another_host_frame() {
    popup_after_message_repaint(false);
}

#[test]
fn menu_popup_observes_a_fullscreen_repaint_without_another_host_frame() {
    popup_after_message_repaint(true);
}

#[test]
fn menu_popup_ordinary_windowed_paints_keep_the_native_zero_offset() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        let mut host = run(vec![]);
        let window = &desktop(&mut host).views[0].as_ref().unwrap().native;
        window.show(true);
        window.resize_client((180, 100)).unwrap();
        window
            .present((100, 100), &[255, 0, 0, 255].repeat(100 * 100))
            .unwrap();
        assert!(yuris_desktop::messages());
        assert!(!window.maximized() && !window.fullscreen());
        let (width, height) = window.client_size().unwrap();
        assert_eq!(
            yuris_desktop::testing::client_pixel(window, (0, height / 2)).unwrap(),
            0
        );
        assert_eq!(
            yuris_desktop::testing::client_pixel(window, (width / 2, height / 2)).unwrap(),
            255
        );
        host.menu_popup(yuris_core::vm::MenuSnapshot {
            items: vec![],
            complete: true,
        })
        .unwrap();
        assert_eq!(desktop(&mut host).popup_point, Some((1003, -1007)));
    });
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

#[test]
fn legacy_menu_bars_bind_vm_definitions_and_route_commands() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        for version in [247, 290] {
            let mut save = define(b"bar/save", b"Save", 1);
            save.1.push(number(4, 0));
            let mut load = define(b"bar/load", b"Load", 1);
            load.1.push(number(6, 0xabcd_1234));
            let mut host = run_version(
                version,
                vec![define(b"bar/", b"Bar", 1), save, load, bind(0, b"bar/")],
            );
            assert!(!host.stubs.contains_key(b"MENU".as_slice()), "{version}");
            let state = menu(&host, 0);
            assert!(state.valid, "{version}: {state:?}");
            // Equal Z puts the newer Load before Save in these versions.
            assert_eq!(
                state
                    .items
                    .iter()
                    .map(|item| (&*item.name, item.state, item.code))
                    .collect::<Vec<_>>(),
                [("Load", 0, 0xabcd_1234), ("Save", 3, 0)],
                "{version}"
            );
            let play = desktop(&mut host);
            assert!(
                !play.graphics.stubs.contains_key("WINDOW MENUID"),
                "{version}"
            );
            yuris_desktop::testing::post_menu_command(
                &play.views[0].as_ref().unwrap().native,
                0xabcd_1234,
            );
            play.pump().unwrap();
            assert_eq!(play.menu_command_slot().get(), 0x1234, "{version}");
        }
    });
}

#[test]
fn legacy_menu_bars_follow_fullscreen_and_detach_like_555() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        for version in [247, 290] {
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
                let mut host = run_version(version, steps);
                let main = menu(&host, 0);
                assert!(main.valid, "{version}: {main:?}");
                assert_eq!(main.items[0].name, if restore { "First" } else { "Second" });
                assert_eq!(menu(&host, 1).handle, 0, "{version}");
                // A window opened after the VM took the menus also reports.
                let play = desktop(&mut host);
                yuris_desktop::testing::post_menu_command(
                    &play.views[1].as_ref().unwrap().native,
                    0x5678_0042,
                );
                play.pump().unwrap();
                assert_eq!(play.menu_command_slot().get(), 0x42, "{version}");
            }
            let host = run_version(
                version,
                vec![
                    define(b"a/", b"A", 1),
                    define(b"a/item", b"First", 1),
                    bind(0, b"a/"),
                    bind(0, b""),
                ],
            );
            assert_eq!(menu(&host, 0).handle, 0, "{version}");
        }
    });
}
