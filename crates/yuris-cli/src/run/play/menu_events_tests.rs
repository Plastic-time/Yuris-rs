use super::*;
use crate::run::{Display, TextHost, layer, sound, text_font, ymv};
use std::collections::HashMap;
use yuris_core::vm::{Host, Program, Stop, VisualOperand};
use yuris_core::ybn::{
    Command, CommandArgument, Commands, Label, Labels, Script, Variable, VariableInitial,
    VariableScope, Variables,
};

fn host() -> TextHost<Vec<u8>, Vec<u8>> {
    let play = Play::new(
        Options {
            muted: true,
            ..Options::default()
        },
        (64, 48),
        b"Menu event test",
        false,
    )
    .unwrap();
    let mut host = TextHost {
        oracle: None,
        stdout: Vec::new(),
        stderr: Vec::new(),
        trace: false,
        choices: None,
        choices_shown: 0,
        product_code: None,
        saves: None,
        assets: Assets::new(&std::env::temp_dir()).unwrap(),
        fonts: text_font::FontState::new(BTreeMap::new()),
        layers: layer::Layers::default(),
        sound: sound::SoundHost::new(None),
        ymv: ymv::Global::default(),
        movie: crate::run::movie::MovieHost::default(),
        dimensions: (64, 48),
        display: Some(Display::Desktop(Box::new(play))),
        steps: 0,
        words: 0,
        commands: [false; 256],
        stubs: BTreeMap::new(),
    };
    host.script_version(555);
    host
}

fn desktop(host: &TextHost<Vec<u8>, Vec<u8>>) -> &Play {
    let Some(Display::Desktop(play)) = &host.display else {
        panic!("missing desktop host")
    };
    play
}

fn print_event_in_caption(host: &mut TextHost<Vec<u8>, Vec<u8>>) {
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
            definition(b"STR", &[b"", b""]),
            definition(b"WINDOW", &[b"CAPTION"]),
            definition(b"END", &[]),
        ],
        trailing: &tail,
    };
    // STR converts the observed integer to text; WINDOW exposes it through
    // the existing caption state. No new event API is used by this fixture.
    let fields = [
        (0u16, 3u8, b'$', 1001u16),
        (1, 1, b'@', 132),
        (0, 3, b'$', 1001),
    ];
    let mut args = Vec::new();
    let mut data = Vec::new();
    for (id, kind, prefix, slot) in fields {
        args.extend(id.to_le_bytes());
        args.extend([kind, 0]);
        args.extend(6u32.to_le_bytes());
        args.extend((data.len() as u32).to_le_bytes());
        data.extend([b'H', 3, 0, prefix]);
        data.extend(slot.to_le_bytes());
    }
    let code = [0, 2, 0, 0, 1, 1, 0, 0, 2, 0, 0, 0];
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(555u32.to_le_bytes());
    for value in [
        3,
        code.len() as u32,
        args.len() as u32,
        data.len() as u32,
        12,
        0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(code);
    bytes.extend(args);
    bytes.extend(data);
    bytes.extend([0; 12]);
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
    let variables = Variables {
        variables: vec![Variable {
            scope: VariableScope::Global,
            extension: 0,
            script_id: 0,
            slot: 132,
            dimensions: vec![],
            initial: VariableInitial::Integer(0),
        }],
    };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    assert!(matches!(
        program.run(host, Limits::default()),
        Ok(Stop::End)
    ));
}

#[test]
fn menu_commands_from_all_game_windows_reach_the_vm_in_message_order() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        for (first, second, expected) in [
            ((0, 0xabcd1234), (1, 0xbeef9876), b"39030".as_slice()),
            ((1, 0xbeef9876), (0, 0xabcd1234), b"4660".as_slice()),
            ((0, 0xabcd1234), (1, 0xbeef0000), b"0".as_slice()),
        ] {
            let mut host = host();
            let Some(Display::Desktop(play)) = &mut host.display else {
                unreachable!()
            };
            play.visual(
                Site {
                    script: 0,
                    offset: 0,
                    line: 0,
                    opcode: 0,
                },
                &VisualCommand {
                    name: b"WINDOW",
                    operands: vec![
                        VisualOperand::new(b"NO", VisualResult::Integer(1)),
                        VisualOperand::new(
                            b"CAPTION",
                            VisualResult::Text(b"Auxiliary menu event".to_vec()),
                        ),
                        VisualOperand::new(b"E", VisualResult::Integer(0)),
                    ],
                },
                &mut host.assets,
            )
            .unwrap();
            for (index, command) in [first, second] {
                yuris_desktop::testing::post_menu_command(
                    &play.views[index].as_ref().unwrap().native,
                    command,
                );
            }
            // Dispatch before Program can route existing windows again.
            play.pump().unwrap();
            print_event_in_caption(&mut host);
            assert_eq!(desktop(&host).views[0].as_ref().unwrap().caption, expected);
        }
    });
}
