use std::collections::HashMap;
use std::io;

use yuris_core::vm::{Error, Host, Limits, Program, Site, Stop, SystemPaths};
use yuris_core::ybn::{
    Command, CommandArgument, Commands, Label, Labels, Script, Variable, VariableInitial,
    VariableScope, Variables,
};

struct Probe {
    snapshot: Option<SystemPaths>,
    versions: Vec<u32>,
    words: Vec<Vec<u8>>,
}

impl Host for Probe {
    fn word(&mut self, _: Site, text: &[u8]) -> io::Result<()> {
        self.words.push(text.to_vec());
        Ok(())
    }

    fn system_paths(&mut self, version: u32) -> io::Result<Option<SystemPaths>> {
        self.versions.push(version);
        Ok(self.snapshot.take())
    }
}

fn run(
    version: u32,
    snapshot: Option<SystemPaths>,
    queries: &[(u8, u16)],
) -> (Result<Stop, Error>, Probe) {
    let commands = Commands {
        reserved: 0,
        commands: vec![
            Command {
                name: b"_",
                arguments: vec![CommandArgument {
                    name: b"",
                    type_code: 0,
                    flags: 0,
                }],
            },
            Command {
                name: b"END",
                arguments: vec![],
            },
        ],
        trailing: &[],
    };
    let mut code = Vec::new();
    let mut args = Vec::new();
    let mut data = Vec::new();
    for &(prefix, slot) in queries {
        code.extend([0, 1, 0, 0]);
        args.extend(0u16.to_le_bytes());
        args.extend([if prefix == b'$' { 3 } else { 1 }, 0]);
        args.extend(6u32.to_le_bytes());
        args.extend((data.len() as u32).to_le_bytes());
        data.extend([b'H', 3, 0, prefix]);
        data.extend(slot.to_le_bytes());
    }
    code.extend([1, 0, 0, 0]);
    let count = (queries.len() + 1) as u32;
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(version.to_le_bytes());
    if version == 290 {
        let mut inline = Vec::new();
        for descriptor in args.as_chunks::<12>().0 {
            inline.extend([0, 1]);
            inline.extend(0u32.to_le_bytes());
            inline.extend(descriptor);
        }
        inline.extend([1, 0]);
        inline.extend(0u32.to_le_bytes());
        for word in [
            inline.len() as u32,
            data.len() as u32,
            32 + inline.len() as u32,
            0,
            0,
            0,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(inline);
        bytes.extend(data);
    } else {
        for word in [
            count,
            code.len() as u32,
            args.len() as u32,
            data.len() as u32,
            count * 4,
            0,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(code);
        bytes.extend(args);
        bytes.extend(data);
        bytes.resize(bytes.len() + count as usize * 4, 0);
    }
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
    let seed = b"M\x07\0\"stale\"";
    let variables = Variables {
        variables: queries
            .iter()
            .map(|&(prefix, slot)| Variable {
                scope: VariableScope::Global,
                extension: 0,
                script_id: 0,
                slot,
                dimensions: vec![],
                initial: if prefix == b'$' {
                    VariableInitial::StringExpression(seed)
                } else {
                    VariableInitial::Integer(91)
                },
            })
            .collect(),
    };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    let mut probe = Probe {
        snapshot,
        versions: vec![],
        words: vec![],
    };
    let result = program.run(&mut probe, Limits::default());
    (result, probe)
}

fn snapshot(save_path: Option<Vec<u8>>, mode: u8) -> SystemPaths {
    SystemPaths {
        save_path,
        app_data: Some(b"app\\\x83\x5c".to_vec()),
        documents: Some(b"documents\\".to_vec()),
        save_mode: mode,
    }
}

#[test]
fn modern_path_getters_use_one_host_snapshot_and_keep_raw_bytes() {
    for version in [481, 555] {
        let (result, probe) = run(
            version,
            Some(snapshot(Some(b"save\\".to_vec()), 0)),
            &[(b'$', 105), (b'$', 106), (b'$', 107), (b'@', 112)],
        );
        assert!(matches!(result, Ok(Stop::End)), "{result:?}");
        assert_eq!(
            probe.words,
            [
                b"save\\".to_vec(),
                b"app\\\x83\x5c".to_vec(),
                b"documents\\".to_vec(),
                b"0".to_vec()
            ]
        );
        assert_eq!(probe.versions, [version]);
    }
}

#[test]
fn version_290_reads_its_save_path_without_modern_slot_aliases() {
    let (result, probe) = run(
        290,
        Some(snapshot(Some(b"save\\".to_vec()), 3)),
        &[(b'$', 52), (b'$', 105), (b'@', 112)],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    // Slot 112 remains a legacy key counter, not the modern save mode.
    assert_eq!(
        probe.words,
        [b"save\\".to_vec(), b"stale".to_vec(), b"-1".to_vec()]
    );
    assert_eq!(probe.versions, [290]);
}

#[test]
fn version_500_reads_its_save_path_from_slot_57() {
    let (result, probe) = run(
        500,
        Some(snapshot(Some(b"save\\".to_vec()), 0)),
        &[(b'$', 57), (b'$', 52), (b'$', 105)],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(probe.words[0], b"save\\");
    assert_ne!(probe.words[1], b"save\\");
    assert_ne!(probe.words[2], b"save\\");
    assert_eq!(probe.versions, [500]);
}

#[test]
fn version_290_does_not_treat_an_unknown_save_path_as_empty() {
    let (result, probe) = run(290, Some(snapshot(None, 0)), &[(b'$', 52)]);
    assert!(matches!(
        result.unwrap_err().fault,
        yuris_core::vm::Fault::Unsupported(_)
    ));
    assert!(probe.words.is_empty());
}

#[test]
fn an_unknown_save_path_does_not_replace_the_selected_mode_with_zero() {
    for version in [481, 555] {
        let (result, probe) = run(version, Some(snapshot(None, 3)), &[(b'@', 112)]);
        assert!(matches!(result, Ok(Stop::End)), "{result:?}");
        assert_eq!(probe.words, [b"3".to_vec()]);
        let (result, probe) = run(version, Some(snapshot(None, 3)), &[(b'$', 105)]);
        assert!(matches!(
            result.unwrap_err().fault,
            yuris_core::vm::Fault::Unsupported(_)
        ));
        assert!(probe.words.is_empty());
    }
}

#[test]
fn a_host_without_paths_keeps_ordinary_variable_reads() {
    for version in [481, 555] {
        let (result, probe) = run(version, None, &[(b'$', 105), (b'@', 112)]);
        assert!(matches!(result, Ok(Stop::End)), "{result:?}");
        assert_eq!(probe.words, [b"stale".to_vec(), b"91".to_vec()]);
    }
}
