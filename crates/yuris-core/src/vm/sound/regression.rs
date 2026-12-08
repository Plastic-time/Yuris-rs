use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::num::NonZeroUsize;

use super::{SoundAsset, SoundFile, SoundOutput, SoundPosition, SoundSamplePosition};
use crate::vm::{Bytes, Effect, Fault, Host, Limits, Operands, Program, Site, State, Stop, Value};
use crate::ybn::{
    Command, CommandArgument, Commands, Label, Labels, Script, Variable, VariableInitial,
    VariableScope, Variables,
};

struct Descriptor {
    id: u16,
    kind: u8,
    assignment: u8,
    bytes: Vec<u8>,
    branch: Option<usize>,
}

fn number(value: i64) -> Vec<u8> {
    let mut bytes = b"L\x08\0".to_vec();
    bytes.extend(value.to_le_bytes());
    bytes
}

pub(super) fn string(value: &[u8]) -> Vec<u8> {
    let mut bytes = vec![b'M'];
    bytes.extend(((value.len() + 2) as u16).to_le_bytes());
    bytes.push(b'"');
    bytes.extend(value);
    bytes.push(b'"');
    bytes
}

fn reference(prefix: u8, slot: u16) -> Vec<u8> {
    let mut bytes = vec![b'H', 3, 0, prefix];
    bytes.extend(slot.to_le_bytes());
    bytes
}

fn definition(name: &'static [u8], kind: u8, flags: u8) -> CommandArgument<'static> {
    CommandArgument {
        name,
        type_code: kind,
        flags,
    }
}

pub(super) struct Fixture {
    version: u32,
    commands: Commands<'static>,
    instructions: Vec<(u8, Vec<Descriptor>)>,
}

impl Fixture {
    pub(super) fn new(version: u32) -> Self {
        let (volume, spatial) = match version {
            247 => (9, 11),
            290 | 500 => (11, 13),
            _ => (12, 14),
        };
        let mut sound = vec![definition(b"ID", 1, 0)];
        let mut end = vec![definition(b"ID", 1, 0)];
        let mut info = vec![definition(b"ID", 1, 0)];
        if version <= 290 {
            for arguments in [&mut sound, &mut end, &mut info] {
                arguments.push(definition(b"NO", 0, 2));
            }
        }
        for name in [
            b"E".as_slice(),
            b"FILE",
            b"PLAY",
            b"PAUSE",
            b"FADE",
            b"START",
            b"RESTART",
            b"END",
            b"LOOP",
            b"VOLUME",
            b"PAN",
            b"PITCH",
            b"SPEED",
        ] {
            if name == b"PAUSE" && version == 247 {
                continue;
            }
            let flag = match name {
                b"E" | b"PLAY" | b"PAUSE" => 3,
                b"FADE" | b"LOOP" => 1,
                b"VOLUME" => volume,
                b"PAN" | b"PITCH" | b"SPEED" => spatial,
                _ => 0,
            };
            sound.push(definition(name, u8::from(name == b"FILE"), flag));
        }
        for name in [
            b"EXIST".as_slice(),
            b"E",
            b"PLAY",
            b"PAUSE",
            b"VOLUME",
            b"PAN",
            b"PITCH",
            b"FILE",
            b"FILETYPE",
            b"START",
            b"RESTART",
            b"END",
            b"LOOP",
            b"LOOPCOUNT",
            b"TIME",
            b"TOTALTIME",
            b"CHANNEL",
            b"BIT",
            b"SAMPLING",
            b"DATALEFT",
            b"DATARIGHT",
            b"CODEC",
        ] {
            if name == b"PAUSE" && version == 247
                || name == b"CODEC" && !matches!(version, 481 | 555)
            {
                continue;
            }
            info.push(definition(name, 0, 3));
        }
        info.push(definition(b"LET", 0, 0));
        Self {
            version,
            commands: Commands {
                reserved: 0,
                commands: vec![
                    Command {
                        name: b"SOUND",
                        arguments: sound,
                    },
                    Command {
                        name: b"SOUNDEND",
                        arguments: end,
                    },
                    Command {
                        name: b"SOUNDINFO",
                        arguments: info,
                    },
                    Command {
                        name: b"WAIT",
                        arguments: vec![definition(b"TIME", 0, 0)],
                    },
                    Command {
                        name: b"_",
                        arguments: vec![definition(b"", 0, 0)],
                    },
                    Command {
                        name: b"END",
                        arguments: vec![],
                    },
                    Command {
                        name: b"LET",
                        arguments: vec![definition(b"SET", 0, 0), definition(b"VALUE", 0, 0)],
                    },
                    Command {
                        name: b"IF",
                        arguments: vec![
                            definition(b"COND", 0, 0),
                            definition(b"ELSE", 0, 0),
                            definition(b"END", 0, 0),
                        ],
                    },
                    Command {
                        name: b"IFEND",
                        arguments: vec![],
                    },
                    Command {
                        name: b"LOOP",
                        arguments: vec![definition(b"END", 0, 0)],
                    },
                    Command {
                        name: b"LOOPEND",
                        arguments: vec![],
                    },
                    Command {
                        name: b"LOOPBREAK",
                        arguments: vec![],
                    },
                ],
                trailing: &[],
            },
            instructions: Vec::new(),
        }
    }

    pub(super) fn command(&mut self, opcode: u8, operands: &[(&[u8], Vec<u8>, u8)]) {
        let arguments = operands
            .iter()
            .map(|(name, bytes, kind)| Descriptor {
                id: self.commands.commands[usize::from(opcode)]
                    .arguments
                    .iter()
                    .position(|arg| arg.name == *name)
                    .unwrap() as u16,
                kind: *kind,
                assignment: 0,
                bytes: bytes.clone(),
                branch: None,
            })
            .collect();
        self.instructions.push((opcode, arguments));
    }

    pub(super) fn sound(&mut self, id: &[u8], operands: &[(&[u8], i64)]) {
        let mut fields = vec![(b"ID".as_slice(), string(id), 3)];
        fields.extend(
            operands
                .iter()
                .map(|&(name, value)| (name, number(value), 1)),
        );
        self.command(0, &fields);
    }

    pub(super) fn file(&mut self, id: &[u8], file: &[u8]) {
        self.command(0, &[(b"ID", string(id), 3), (b"FILE", string(file), 3)]);
    }

    pub(super) fn query(&mut self, id: &[u8], field: &[u8]) {
        let text = field == b"FILE";
        self.command(
            2,
            &[
                (b"ID", string(id), 3),
                (field, number(0), 1),
                (
                    b"LET",
                    reference(
                        if text { b'$' } else { b'@' },
                        if text { 1001 } else { 1000 },
                    ),
                    if text { 3 } else { 1 },
                ),
            ],
        );
        self.command(
            4,
            &[(
                b"",
                reference(
                    if text { b'$' } else { b'@' },
                    if text { 1001 } else { 1000 },
                ),
                if text { 3 } else { 1 },
            )],
        );
    }

    pub(super) fn wait(&mut self, millis: i64) {
        self.command(3, &[(b"TIME", number(millis), 1)]);
    }

    fn selectors(&mut self, id: &[u8], fields: &[&[u8]]) {
        let mut operands = vec![(b"ID".as_slice(), string(id), 3)];
        operands.extend(fields.iter().map(|&field| (field, number(0), 1)));
        operands.push((b"LET", reference(b'@', 1000), 1));
        self.command(2, &operands);
        self.command(4, &[(b"", reference(b'@', 1000), 1)]);
    }

    fn poll_until_stopped(&mut self) {
        let start = self.instructions.len();
        self.instructions.push((
            9,
            vec![Descriptor {
                id: 0,
                kind: 0,
                assignment: 0,
                bytes: vec![],
                branch: Some(0),
            }],
        ));
        self.command(
            2,
            &[
                (b"ID", string(b"voice"), 3),
                (b"PLAY", number(0), 1),
                (b"LET", reference(b'@', 1000), 1),
            ],
        );
        let mut condition = reference(b'@', 1000);
        condition.extend(number(0));
        condition.extend(b"=\0\0");
        let conditional = self.instructions.len();
        self.instructions.push((
            7,
            vec![
                Descriptor {
                    id: 0,
                    kind: 1,
                    assignment: 0,
                    bytes: condition,
                    branch: None,
                },
                Descriptor {
                    id: 1,
                    kind: 0,
                    assignment: 0,
                    bytes: vec![],
                    branch: Some(0),
                },
                Descriptor {
                    id: 2,
                    kind: 0,
                    assignment: 0,
                    bytes: vec![],
                    branch: Some(0),
                },
            ],
        ));
        self.command(11, &[]);
        let if_end = self.instructions.len();
        self.command(8, &[]);
        let loop_end = self.instructions.len();
        self.command(10, &[]);
        self.instructions[start].1[0].branch = Some(loop_end);
        self.instructions[conditional].1[1].branch = Some(if_end);
        self.instructions[conditional].1[2].branch = Some(if_end);
    }

    pub(super) fn run(self, host: &mut impl Host) -> Result<Stop, crate::vm::Error> {
        self.run_with_limits(host, Limits::default())
    }

    fn run_with_limits(
        self,
        host: &mut impl Host,
        limits: Limits,
    ) -> Result<Stop, crate::vm::Error> {
        self.with_program(|program| program.run(host, limits))
    }

    fn with_program<R>(mut self, action: impl FnOnce(&Program<'_>) -> R) -> R {
        self.command(5, &[]);
        let mut data = Vec::<u8>::new();
        let mut code = Vec::<u8>::new();
        let mut descriptors = Vec::<u8>::new();
        let mut offset = 0;
        let addresses: Vec<_> = self
            .instructions
            .iter()
            .map(|(_, arguments)| {
                let address = offset;
                offset += if self.version <= 290 {
                    6 + 12 * arguments.len()
                } else {
                    1
                };
                address as u32
            })
            .collect();
        for (line, (opcode, arguments)) in self.instructions.iter().enumerate() {
            code.extend([*opcode, arguments.len() as u8]);
            if self.version <= 290 {
                code.extend((line as u32 + 1).to_le_bytes());
            } else {
                code.extend([0; 2]);
            }
            for argument in arguments {
                let mut descriptor = argument.id.to_le_bytes().to_vec();
                descriptor.extend([argument.kind, argument.assignment]);
                if let Some(target) = argument.branch {
                    descriptor.extend(addresses[target].to_le_bytes());
                    descriptor.extend(0u32.to_le_bytes());
                } else {
                    descriptor.extend((argument.bytes.len() as u32).to_le_bytes());
                    descriptor.extend((data.len() as u32).to_le_bytes());
                    data.extend(&argument.bytes);
                }
                if self.version <= 290 {
                    code.extend(descriptor);
                } else {
                    descriptors.extend(descriptor);
                }
            }
        }
        let mut bytes = b"YSTB".to_vec();
        bytes.extend(self.version.to_le_bytes());
        if self.version <= 290 {
            for word in [
                code.len() as u32,
                data.len() as u32,
                32 + code.len() as u32,
                0,
                0,
                0,
            ] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend(code);
            bytes.extend(data);
        } else {
            for word in [
                self.instructions.len() as u32,
                code.len() as u32,
                descriptors.len() as u32,
                data.len() as u32,
                self.instructions.len() as u32 * 4,
                0,
            ] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend(code);
            bytes.extend(descriptors);
            bytes.extend(data);
            for line in 1..=self.instructions.len() as u32 {
                bytes.extend(line.to_le_bytes());
            }
        }
        let scripts = HashMap::from([(1, Script::read(bytes, &self.commands, Some(0)).unwrap())]);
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
            variables: [
                VariableInitial::Integer(0),
                VariableInitial::StringExpression(&[]),
                VariableInitial::Float(0.0),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, initial)| Variable {
                scope: VariableScope::Global,
                extension: 0,
                script_id: 1,
                slot: 1000 + index as u16,
                dimensions: vec![],
                initial,
            })
            .chain([Variable {
                scope: VariableScope::Global,
                extension: 0,
                script_id: 1,
                slot: 4,
                dimensions: vec![],
                initial: VariableInitial::Integer(1),
            }])
            .collect(),
        };
        action(&Program {
            scripts: &scripts,
            commands: &self.commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        })
    }
}

#[test]
fn live_driver_receives_validated_normalized_commands_and_ordered_results() {
    use super::{SoundDriver, SoundReply, SoundRequest, SoundValue};
    #[derive(Default)]
    struct Driver {
        requests: Vec<SoundRequest>,
        lines: Vec<Vec<u8>>,
        enabled: bool,
        missing: bool,
    }
    impl SoundDriver for Driver {
        fn request(&mut self, request: SoundRequest) -> Result<SoundReply, Fault> {
            let reply = match &request {
                SoundRequest::Query { .. } if self.missing => vec![None],
                SoundRequest::Query { fields, .. } => fields
                    .iter()
                    .map(|field| {
                        Some(if field == b"FILE" {
                            SoundValue::File(b"native.wav".to_vec())
                        } else {
                            SoundValue::Integer(314)
                        })
                    })
                    .collect(),
                _ => Vec::new(),
            };
            self.requests.push(request);
            Ok(reply)
        }
    }
    impl Host for Driver {
        fn word(&mut self, _: Site, bytes: &[u8]) -> io::Result<()> {
            self.lines.push(bytes.to_vec());
            Ok(())
        }
        fn sound_enabled(&self) -> bool {
            self.enabled
        }
        fn sound_driver(&mut self) -> Option<&mut dyn SoundDriver> {
            Some(self)
        }
    }
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(b"voice", &[(b"PLAY", 1), (b"PAN", 128)]);
        fixture.query(b"voice", b"PLAY");
        fixture.query(b"voice", b"FILE");
        fixture.command(1, &[(b"ID", string(b"voice"), 3)]);
        let mut driver = Driver {
            enabled: true,
            ..Driver::default()
        };
        fixture.run(&mut driver).unwrap();
        assert_eq!(driver.lines, [b"314".as_slice(), b"native.wav"]);
        assert_eq!(driver.requests.len(), 5);
        let expected = if version == 247 {
            b"voice".as_slice()
        } else {
            b"S0/voice"
        };
        match &driver.requests[0] {
            SoundRequest::Set { id, file, .. } => {
                assert_eq!(id, expected);
                assert_eq!(file.as_deref(), Some(b"tone".as_slice()));
            }
            _ => panic!("missing FILE"),
        }
        match &driver.requests[1] {
            SoundRequest::Set { id, numbers, .. } => {
                assert_eq!(id, expected);
                assert_eq!(numbers, &[(b"PLAY".to_vec(), 1), (b"PAN".to_vec(), 128)]);
            }
            _ => panic!("missing PLAY"),
        }
        assert!(matches!(&driver.requests[4],SoundRequest::Remove(id) if id==expected));
        let mut fixture = Fixture::new(version);
        fixture.sound(b"missing", &[(b"PAN", 513)]);
        let mut disabled = Driver::default();
        assert!(fixture.run(&mut disabled).is_err());
        assert!(disabled.requests.is_empty());
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"missing");
        fixture.query(b"voice", b"PLAY");
        fixture.run(&mut disabled).unwrap();
        assert_eq!(
            disabled.requests.len(),
            1,
            "disabled SOUND still allows SOUNDINFO"
        );
        let mut fixture = Fixture::new(version);
        fixture.selectors(b"voice", &[b"FILE", b"DATALEFT"]);
        let mut driver = Driver {
            enabled: true,
            ..Driver::default()
        };
        let error = fixture.run(&mut driver).unwrap_err();
        assert!(matches!(error.fault, Fault::Invalid("sound result type")));
        assert_eq!(
            driver.requests.len(),
            1,
            "later queries must not run after a result type fault"
        );
        assert!(
            matches!(&driver.requests[0], SoundRequest::Query { fields, .. } if fields == &[b"FILE".to_vec()])
        );
        let mut fixture = Fixture::new(version);
        fixture.selectors(b"voice", &[b"PAN", b"TIME", b"EXIST"]);
        let mut driver = Driver {
            enabled: true,
            ..Driver::default()
        };
        fixture.run(&mut driver).unwrap();
        assert_eq!(driver.lines, [b"314"]);
        assert!(
            matches!(&driver.requests[..], [SoundRequest::Query { fields, .. }] if fields == &[b"EXIST".to_vec()])
        );

        let mut fixture = Fixture::new(version);
        fixture.command(
            6,
            &[
                (b"SET", reference(b'@', 1000), 1),
                (b"VALUE", number(73), 1),
            ],
        );
        fixture.selectors(b"voice", &[]);
        let mut driver = Driver {
            enabled: true,
            ..Driver::default()
        };
        fixture.run(&mut driver).unwrap();
        assert_eq!(
            driver.lines,
            [b"73"],
            "no selected field preserves the destination"
        );
        assert!(
            matches!(&driver.requests[..], [SoundRequest::Query { fields, .. }] if fields.is_empty())
        );

        let mut fixture = Fixture::new(version);
        fixture.command(
            6,
            &[
                (b"SET", reference(b'@', 1000), 1),
                (b"VALUE", number(73), 1),
            ],
        );
        fixture.selectors(b"missing", &[b"FILETYPE", b"TIME"]);
        let mut driver = Driver {
            enabled: true,
            missing: true,
            ..Driver::default()
        };
        fixture.run(&mut driver).unwrap();
        assert_eq!(
            driver.lines,
            [b"0"],
            "a missing node clears the destination once"
        );
        assert_eq!(driver.requests.len(), 1);
    }
}

#[derive(Default)]
pub(super) struct Recording {
    pub(super) lines: Vec<Vec<u8>>,
    prepared: usize,
    disabled: bool,
    assets: usize,
    samples: usize,
    instructions: usize,
    pub(super) prepare_results: VecDeque<bool>,
    retry_555: bool,
    play_retry_reads: Cell<usize>,
    record_output: bool,
    output_events: usize,
}

impl Host for Recording {
    fn sound_output_enabled(&self) -> bool {
        self.record_output
    }
    fn owns_sound_cursor(&self) -> bool {
        false
    }
    fn sound_output(&mut self, _: SoundOutput<'_>) -> io::Result<()> {
        self.output_events += 1;
        Ok(())
    }
    fn instruction(&mut self, _: Site, _: &Command<'_>) -> io::Result<()> {
        self.instructions += 1;
        Ok(())
    }
    fn word(&mut self, _: Site, text: &[u8]) -> io::Result<()> {
        self.lines.push(text.to_vec());
        Ok(())
    }
    fn effect(&mut self, _: &Command<'_>, _: &Script, _: &[crate::ybn::Argument]) -> Effect {
        Effect::Ignore
    }
    fn sound_enabled(&self) -> bool {
        !self.disabled
    }
    fn sound_play_retry(&self) -> Option<super::SoundPlayRetry> {
        self.play_retry_reads.set(self.play_retry_reads.get() + 1);
        Some(if self.retry_555 {
            super::SoundPlayRetry::Retry
        } else {
            super::SoundPlayRetry::Acknowledge
        })
    }
    fn sound_asset(&mut self, name: &[u8]) -> io::Result<SoundAsset> {
        self.assets += 1;
        Ok(match name {
            b"tone" | b"tone44k" | b"vorbis" | b"vorbis-long" | b"mono8" | b"stereo8"
            | b"minimum" | b"late-bad" => SoundAsset::Loaded(SoundFile {
                name: match name {
                    b"vorbis" => b"audio/tone.ogg".as_slice(),
                    b"vorbis-long" => b"audio/tone-long.ogg",
                    b"mono8" => b"audio/mono8.wav",
                    b"stereo8" => b"audio/stereo8.wav",
                    b"minimum" => b"audio/minimum.wav",
                    b"late-bad" => b"audio/late-bad.wav",
                    b"tone44k" => b"audio/tone44k.wav",
                    _ => b"audio/tone.wav",
                }
                .to_vec(),
                file_type: if matches!(name, b"vorbis" | b"vorbis-long") {
                    1
                } else {
                    2
                },
                codec: i8::from(matches!(name, b"vorbis" | b"vorbis-long")),
                channels: if name == b"mono8" { 1 } else { 2 },
                bits_per_sample: if matches!(name, b"mono8" | b"stereo8") {
                    8
                } else {
                    16
                },
                sample_rate: if name == b"tone44k" { 44100 } else { 1000 },
                frames: if name == b"tone44k" {
                    44100
                } else if name == b"vorbis-long" {
                    1000
                } else {
                    500
                },
                total_ms: if matches!(name, b"tone44k" | b"vorbis-long") {
                    1000
                } else {
                    500
                },
            }),
            b"broken" => SoundAsset::Invalid {
                name: b"audio/broken.ogg".to_vec(),
                file_type: 1,
            },
            b"broken-wav" => SoundAsset::Invalid {
                name: b"audio/broken.wav".to_vec(),
                file_type: 2,
            },
            b"unsupported" => SoundAsset::Invalid {
                name: b"audio/unsupported.bin".to_vec(),
                file_type: 0,
            },
            _ => SoundAsset::Missing,
        })
    }
    fn sound_prepare(&mut self, name: &[u8]) -> io::Result<bool> {
        self.prepared += 1;
        if let Some(prepared) = self.prepare_results.pop_front() {
            return Ok(prepared);
        }
        Ok(!matches!(
            name,
            b"audio/late-bad.wav" | b"audio/broken.ogg" | b"audio/broken.wav"
        ))
    }
    fn sound_sample(&mut self, name: &[u8], frame: u64, channel: u16) -> io::Result<Option<i16>> {
        self.samples += 1;
        let frames = if name == b"audio/tone44k.wav" {
            44100
        } else {
            500
        };
        Ok((frame < frames).then(|| {
            if matches!(name, b"audio/mono8.wav" | b"audio/stereo8.wav") {
                if channel == 0 { -127 * 256 } else { 73 * 256 }
            } else if name == b"audio/minimum.wav" {
                i16::MIN
            } else if channel == 0 {
                (frame as i16).wrapping_mul(13).wrapping_sub(723)
            } else {
                509
            }
        }))
    }
}

#[test]
fn sound_metadata_and_recursive_removal_reach_full_vm_queries() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.query(b"voice", b"EXIST");
        fixture.query(b"voice", b"FILE");
        fixture.query(b"voice", b"TOTALTIME");
        fixture.command(1, &[(b"ID", string(b"voice"), 3)]);
        fixture.query(b"voice", b"EXIST");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(
            host.lines,
            [
                b"1".to_vec(),
                b"audio/tone.wav".to_vec(),
                b"500".to_vec(),
                b"0".to_vec()
            ],
            "{version}"
        );
        assert_eq!(host.prepared, 0, "FILE probes metadata before playback");
    }
}

#[test]
fn virtual_sound_device_and_readonly_namespace_are_builtin_values() {
    for (version, slot, directory) in [
        (247, 64, b"".as_slice()),
        (290, 66, b"S0"),
        (481, 129, b"S0"),
        (500, 77, b"S0"),
        (555, 129, b"S0"),
    ] {
        let mut fixture = Fixture::new(version);
        fixture.command(4, &[(b"", reference(b'$', slot), 3)]);
        fixture.command(4, &[(b"", reference(b'@', 4), 1)]);
        let mut host = Recording {
            disabled: true,
            ..Recording::default()
        };
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        let mut expected = Vec::new();
        if !directory.is_empty() {
            expected.push(directory.to_vec());
        }
        expected.push(b"0".to_vec());
        assert_eq!(host.lines, expected, "{version}");
    }
}

pub(super) fn lines(values: &[i64]) -> Vec<Vec<u8>> {
    values
        .iter()
        .map(|value| value.to_string().into_bytes())
        .collect()
}

fn private_sound_id(version: u32) -> &'static [u8] {
    if version == 247 {
        b":YU-RIS_SYSTEM_MUTE_999999999"
    } else {
        b":ROOT"
    }
}

fn query_sound_metadata(fixture: &mut Fixture, id: &[u8]) {
    for field in [
        b"FILE".as_slice(),
        b"FILETYPE",
        b"EXIST",
        b"PLAY",
        b"VOLUME",
        b"TOTALTIME",
        b"END",
        b"CHANNEL",
        b"BIT",
        b"SAMPLING",
    ] {
        fixture.query(id, field);
    }
    if matches!(fixture.version, 481 | 555) {
        fixture.query(id, b"CODEC");
    }
}

fn metadata_lines(filename: &[u8], values: &[i64]) -> Vec<Vec<u8>> {
    let mut result = Vec::new();
    if !filename.is_empty() {
        result.push(filename.to_vec());
    }
    result.extend(lines(values));
    result
}

#[test]
fn sound_all_numeric_fields_and_query_priority_use_the_native_order() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(
            b"voice",
            &[
                (b"START", 17),
                (b"RESTART", 73),
                (b"END", 341),
                (b"LOOP", 3),
                (b"PAN", 73),
                (b"PITCH", 389),
                (b"SPEED", 511),
                (b"VOLUME", 173),
                (b"E", 0),
            ],
        );
        fixture.query(b"voice", b"VOLUME");
        fixture.sound(b"voice", &[(b"PLAY", 1)]);
        for field in [
            b"START".as_slice(),
            b"RESTART",
            b"END",
            b"LOOP",
            b"LOOPCOUNT",
            b"TIME",
            b"E",
            b"VOLUME",
            b"PAN",
            b"PITCH",
            b"PLAY",
            b"FILETYPE",
            b"TOTALTIME",
            b"CHANNEL",
            b"BIT",
            b"SAMPLING",
        ] {
            fixture.query(b"voice", field);
        }
        fixture.selectors(b"voice", &[b"E", b"EXIST"]);
        fixture.selectors(b"voice", &[b"BIT", b"FILETYPE", b"SAMPLING"]);
        fixture.selectors(b"voice", &[]);
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        // The fade of the pass that PLAY waits for stores VOLUME 0.
        assert_eq!(
            host.lines,
            lines(&[
                256, 17, 73, 341, 3, 0, 17, 0, 0, 73, 389, 1, 2, 500, 2, 16, 1000, 1, 1000, 1000
            ]),
            "{version}"
        );
        assert_eq!(host.prepared, 1);
    }
}

#[test]
fn sound_info_without_selectors_preserves_existing_nodes_and_clears_missing_nodes() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.file(b"empty", b"missing");
        let mut ids = vec![(b"voice".as_slice(), true), (b"empty".as_slice(), true)];
        if version != 247 {
            fixture.sound(b"group/", &[]);
            ids.push((b"group/", true));
        }
        ids.push((b"absent", false));
        let mut expected = Vec::new();
        for (id, exists) in ids {
            for (prefix, slot, kind, initial) in [
                (b'@', 1000, 1, number(73)),
                (b'$', 1001, 3, string(b"keep")),
            ] {
                fixture.command(
                    6,
                    &[
                        (b"SET", reference(prefix, slot), kind),
                        (b"VALUE", initial, kind),
                    ],
                );
                fixture.command(
                    2,
                    &[
                        (b"ID", string(id), 3),
                        (b"LET", reference(prefix, slot), kind),
                    ],
                );
                fixture.command(4, &[(b"", reference(prefix, slot), kind)]);
                if prefix == b'@' {
                    expected.extend(lines(&[if exists { 73 } else { 0 }]));
                } else if exists {
                    expected.push(b"keep".to_vec());
                }
            }
        }
        fixture.command(4, &[(b"", string(b"done"), 3)]);
        expected.push(b"done".to_vec());
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, expected, "{version}");
        assert_eq!((host.assets, host.prepared), (2, 0));
    }
}

#[test]
fn sound_async_updates_wait_for_a_worker_or_a_later_synchronous_operation() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(
            b"voice",
            &[(b"VOLUME", 73), (b"START", 900), (b"RESTART", 901)],
        );
        fixture.query(b"voice", b"VOLUME");
        fixture.file(b"other", b"tone");
        fixture.query(b"voice", b"VOLUME");
        fixture.query(b"voice", b"START");
        fixture.query(b"voice", b"RESTART");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(
            host.lines,
            lines(if version <= 290 {
                &[256, 73, 900, 901]
            } else {
                &[256, 73, 0, 0]
            }),
            "{version}"
        );
    }
}

#[test]
fn observing_sound_output_keeps_clock_owned_cursors_moving() {
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for version in [247, 290, 481, 500, 555] {
        let case = || {
            let mut fixture = Fixture::new(version);
            fixture.file(b"voice", b"tone");
            fixture.sound(b"voice", &[(b"LOOP", 2), (b"PLAY", 1)]);
            fixture.wait(1000);
            fixture.query(b"voice", b"PLAY");
            fixture.query(b"voice", b"LOOPCOUNT");
            fixture
        };
        let mut ordinary = Recording::default();
        assert_eq!(case().run(&mut ordinary).unwrap(), Stop::End);
        let target = lines(&[0, if version <= 290 { 2 } else { 0 }]);
        assert_eq!(ordinary.lines, target, "ordinary {version}");
        let mut observer = Recording {
            record_output: true,
            ..Recording::default()
        };
        assert_eq!(case().run(&mut observer).unwrap(), Stop::End);
        assert!(observer.output_events > 0);
        actual.push((version, observer.lines));
        expected.push((version, target));
    }
    assert_eq!(actual, expected);
}

#[test]
fn observing_sound_output_keeps_clock_owned_samples_unchanged() {
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for version in [247, 290, 481, 500, 555] {
        let case = || {
            let mut fixture = Fixture::new(version);
            fixture.file(b"voice", b"tone");
            fixture.sound(b"voice", &[(b"PLAY", 1)]);
            fixture.wait(100);
            fixture.query(b"voice", b"DATALEFT");
            fixture.query(b"voice", b"DATARIGHT");
            fixture
        };
        let mut ordinary = Recording::default();
        assert_eq!(case().run(&mut ordinary).unwrap(), Stop::End);
        assert!(ordinary.lines.iter().all(|line| line != b"-1"));
        let mut observer = Recording {
            record_output: true,
            ..Recording::default()
        };
        assert_eq!(case().run(&mut observer).unwrap(), Stop::End);
        assert!(observer.output_events > 0);
        actual.push((version, observer.lines));
        expected.push((version, ordinary.lines));
    }
    assert_eq!(actual, expected);
}

#[test]
fn natural_sound_completion_preserves_old_counts_and_clears_modern_counts() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(b"voice", &[(b"LOOP", 2), (b"PLAY", 1)]);
        fixture.wait(1000);
        for field in [
            b"PLAY".as_slice(),
            b"TIME",
            b"LOOP",
            b"LOOPCOUNT",
            b"EXIST",
            b"END",
            b"START",
            b"RESTART",
            b"DATALEFT",
            b"DATARIGHT",
        ] {
            fixture.query(b"voice", field);
        }
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        let count = if version <= 290 { 2 } else { 0 };
        let data = if matches!(version, 247 | 290 | 500) {
            4000
        } else {
            -1
        };
        assert_eq!(
            host.lines,
            lines(&[0, 0, count, count, 1, 500, 0, 0, data, data]),
            "{version}"
        );
    }
}

#[test]
fn fade_out_completion_has_version_specific_volume_reset() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(b"voice", &[(b"PLAY", 1)]);
        fixture.wait(20);
        fixture.sound(b"voice", &[(b"PLAY", 0), (b"FADE", 11)]);
        fixture.query(b"voice", b"PLAY");
        fixture.wait(40);
        fixture.query(b"voice", b"PLAY");
        fixture.query(b"voice", b"VOLUME");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(
            host.lines,
            lines(&[1, 0, if version <= 290 { 0 } else { 256 }]),
            "{version}"
        );
    }
}

#[test]
fn pause_keeps_play_true_and_restores_only_the_fields_each_version_preserves() {
    for version in [290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(
            b"voice",
            &[
                (b"START", 17),
                (b"RESTART", 73),
                (b"END", 341),
                (b"LOOP", 1),
                (b"PLAY", 1),
            ],
        );
        fixture.wait(40);
        fixture.sound(b"voice", &[(b"PAUSE", 1)]);
        for field in [
            b"START".as_slice(),
            b"RESTART",
            b"END",
            b"PLAY",
            b"PAUSE",
            b"TIME",
        ] {
            fixture.query(b"voice", field);
        }
        fixture.wait(100);
        fixture.query(b"voice", b"TIME");
        fixture.sound(b"voice", &[(b"PAUSE", 0)]);
        for field in [b"START".as_slice(), b"RESTART", b"END", b"TIME", b"PAUSE"] {
            fixture.query(b"voice", field);
        }
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        let reset = matches!(version, 290 | 500);
        assert_eq!(
            host.lines,
            lines(&[
                if reset { 0 } else { 17 },
                if reset { 0 } else { 73 },
                341,
                1,
                1,
                57,
                57,
                57,
                if reset { 0 } else { 73 },
                if reset { 500 } else { 341 },
                57,
                0
            ]),
            "{version}"
        );
        assert_eq!(host.prepared, 2);
    }
}

#[test]
fn data_queries_use_old_byte_rate_and_modern_next_frame_left_sample() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.query(b"voice", b"DATALEFT");
        fixture.sound(b"voice", &[(b"LOOP", 1), (b"PLAY", 1)]);
        fixture.query(b"voice", b"DATALEFT");
        fixture.query(b"voice", b"DATARIGHT");
        fixture.wait(20);
        fixture.query(b"voice", b"DATALEFT");
        fixture.query(b"voice", b"DATARIGHT");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(
            host.lines,
            lines(if matches!(version, 247 | 290 | 500) {
                &[4000; 5]
            } else {
                &[0, 723, 710, 463, 450]
            }),
            "{version}"
        );
    }
}

#[test]
fn host_sound_position_separates_worker_time_from_instant_samples_and_padding() {
    struct Positioned {
        recording: Recording,
        positions: VecDeque<Option<SoundPosition>>,
        calls: usize,
    }
    impl Host for Positioned {
        fn sound_output_enabled(&self) -> bool {
            self.recording.record_output
        }
        fn owns_sound_cursor(&self) -> bool {
            false
        }
        fn word(&mut self, site: Site, text: &[u8]) -> io::Result<()> {
            self.recording.word(site, text)
        }
        fn effect(&mut self, _: &Command<'_>, _: &Script, _: &[crate::ybn::Argument]) -> Effect {
            Effect::Ignore
        }
        fn sound_asset(&mut self, name: &[u8]) -> io::Result<SoundAsset> {
            let mut asset = self.recording.sound_asset(name)?;
            if let SoundAsset::Loaded(file) = &mut asset {
                file.frames = 2000;
                file.total_ms = 2000;
            }
            Ok(asset)
        }
        fn sound_prepare(&mut self, name: &[u8]) -> io::Result<bool> {
            self.recording.sound_prepare(name)
        }
        fn sound_position(&mut self, _: &[u8]) -> io::Result<Option<SoundPosition>> {
            self.calls += 1;
            Ok(self.positions.pop_front().expect("unexpected cursor read"))
        }
        fn sound_sample(
            &mut self,
            name: &[u8],
            frame: u64,
            channel: u16,
        ) -> io::Result<Option<i16>> {
            Ok((name == b"audio/tone.wav" && frame < 2000).then(|| {
                if channel == 0 {
                    frame as i16 * 13 - 723
                } else {
                    509
                }
            }))
        }
    }
    for (version, record_output) in [(481, false), (481, true), (555, false), (555, true)] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(b"voice", &[(b"LOOP", 1), (b"PLAY", 1)]);
        fixture.wait(20);
        for field in [
            b"TIME".as_slice(),
            b"DATALEFT",
            b"DATARIGHT",
            b"TIME",
            b"DATALEFT",
            b"DATARIGHT",
            b"DATALEFT",
            b"DATARIGHT",
            b"DATARIGHT",
            b"TIME",
        ] {
            fixture.query(b"voice", field);
        }
        let mut host = Positioned {
            recording: Recording {
                record_output,
                ..Recording::default()
            },
            // The natural ends of the pass that PLAY waits for and of the
            // pass at 20 read the first two.
            positions: [
                (0, SoundSamplePosition::Unavailable),
                (148, SoundSamplePosition::Unavailable),
                (812, SoundSamplePosition::SourceByte(364)),
                (812, SoundSamplePosition::SourceByte(364)),
                (812, SoundSamplePosition::SourceByte(4364)),
                (812, SoundSamplePosition::SourceByte(4364)),
                (812, SoundSamplePosition::Silence),
                (812, SoundSamplePosition::Unavailable),
                (812, SoundSamplePosition::SourceByte(u64::MAX)),
            ]
            .map(|(time_bytes, sample)| Some(SoundPosition { time_bytes, sample }))
            .into(),
            calls: 0,
        };
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        // PCM stereo16 at 1 kHz: 148 bytes is 37 ms. Source byte 364 is
        // frame 91; left=91*13-723=460, native right=frame 92 left=473.
        // Source byte 4364 exceeds the 4000-byte ring: frames 1091/1092
        // give 13460/13473. Reducing it modulo the ring would give 460/473.
        assert_eq!(
            host.recording.lines,
            lines(&[37, 460, 473, 37, 13460, 13473, 0, -1, -1, 37]),
            "{version}"
        );
        assert_eq!(host.calls, 9);

        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(b"voice", &[(b"LOOP", 1), (b"PLAY", 1)]);
        fixture.wait(20);
        for field in [b"TIME".as_slice(), b"DATALEFT", b"DATARIGHT", b"TIME"] {
            fixture.query(b"voice", field);
        }
        let mut host = Positioned {
            recording: Recording {
                record_output,
                ..Recording::default()
            },
            positions: [None; 4].into(),
            calls: 0,
        };
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.recording.lines, lines(&[20, 463, 450, 20]));
        assert_eq!(host.calls, 4);
    }
}

#[test]
fn data_queries_read_new_buffers_and_padding() {
    for version in [481, 555] {
        for (file, empty) in [(b"tone".as_slice(), 0), (b"mono8", 128), (b"stereo8", 128)] {
            let mut fixture = Fixture::new(version);
            let data = |fixture: &mut Fixture| {
                fixture.query(b"voice", b"DATALEFT");
                fixture.query(b"voice", b"DATARIGHT");
            };
            // FILE builds a silent buffer and PLAY fills it.
            fixture.file(b"voice", file);
            data(&mut fixture);
            // The padding after the last pass is the byte zero, also in 8-bit.
            fixture.sound(b"voice", &[(b"LOOP", 1_i64 << 31), (b"PLAY", 1)]);
            fixture.wait(520);
            data(&mut fixture);
            // A pause releases the buffer, and so does the end.
            fixture.sound(b"voice", &[(b"PAUSE", 1)]);
            data(&mut fixture);
            fixture.sound(b"voice", &[(b"PAUSE", 0), (b"PLAY", 0)]);
            fixture.wait(60);
            data(&mut fixture);
            // A missing replacement leaves no buffer either.
            fixture.file(b"voice", file);
            fixture.file(b"voice", b"absent");
            data(&mut fixture);
            let mut host = Recording::default();
            assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
            assert_eq!(
                host.lines,
                lines(&[0, 0, empty, empty, -1, -1, -1, -1, -1, -1]),
                "{version}"
            );
        }
    }
}

#[test]
fn sound_pcm8_queries_and_signed_minimum_match_the_native_sample_width() {
    for version in [481, 555] {
        let mut fixture = Fixture::new(version);
        for file in [b"mono8".as_slice(), b"stereo8", b"minimum"] {
            fixture.file(b"voice", file);
            fixture.sound(b"voice", &[(b"LOOP", 1), (b"PLAY", 1)]);
            for field in [
                b"BIT".as_slice(),
                b"CHANNEL",
                b"DATALEFT",
                b"DATARIGHT",
                b"CODEC",
            ] {
                fixture.query(b"voice", field);
            }
        }
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(
            host.lines,
            lines(&[
                8, 1, 127, 127, 0, 8, 2, 127, 73, 0, 16, 2, -32768, -32768, 0
            ])
        );
    }
}

#[test]
fn sound_full_64bit_play_pause_and_ignored_assignments_differ_from_low32_fields() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(b"voice", &[(b"VOLUME", 173)]);
        fixture.file(b"other", b"tone");
        fixture.sound(b"voice", &[(b"VOLUME", 73)]);
        fixture
            .instructions
            .last_mut()
            .unwrap()
            .1
            .last_mut()
            .unwrap()
            .assignment = 1;
        fixture.file(b"other", b"tone");
        fixture.query(b"voice", b"VOLUME");
        fixture.sound(b"voice", &[(b"PLAY", 1), (b"E", (1_i64 << 32) + 1)]);
        fixture.wait(20);
        fixture.query(b"voice", b"E");
        if version != 247 {
            fixture.sound(b"voice", &[(b"PAUSE", 1)]);
            fixture.sound(b"voice", &[(b"PAUSE", (1_i64 << 32) + 1)]);
            fixture.query(b"voice", b"PAUSE");
        }
        fixture.sound(b"voice", &[(b"PLAY", (1_i64 << 32) + 1)]);
        fixture.wait(40);
        fixture.query(b"voice", b"PLAY");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(
            host.lines,
            lines(if version == 247 {
                &[73, 1, 0]
            } else {
                &[73, 1, 0, 0]
            }),
            "{version}"
        );
    }
}

#[test]
fn repeated_sound_operands_are_all_checked_and_the_final_value_wins() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.command(
            0,
            &[
                (b"ID", string(b"first"), 3),
                (b"ID", string(b"last"), 3),
                (b"FILE", string(b"tone"), 3),
                (b"VOLUME", number(173), 1),
                (b"VOLUME", number(73), 1),
            ],
        );
        fixture.file(b"other", b"tone");
        fixture.query(b"first", b"EXIST");
        fixture.query(b"last", b"EXIST");
        fixture.query(b"last", b"VOLUME");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, lines(&[0, 1, 73]), "{version}");
    }
}

#[test]
fn old_number_suffixes_keep_the_entire_integer_and_ids_keep_their_case() {
    for version in [247, 290] {
        let mut fixture = Fixture::new(version);
        fixture.command(
            0,
            &[
                (b"ID", string(b"Voice"), 3),
                (b"NO", number((1_i64 << 32) + 7), 1),
                (b"FILE", string(b"tone"), 3),
            ],
        );
        fixture.query(b"Voice.4294967303", b"EXIST");
        fixture.query(b"Voice.7", b"EXIST");
        fixture.query(b"voice.4294967303", b"EXIST");
        fixture.command(0, &[(b"NO", number(7), 1), (b"FILE", string(b"tone"), 3)]);
        fixture.query(b".7", b"EXIST");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, lines(&[1, 0, 0, 1]), "{version}");
    }
}

#[test]
fn group_pause_changes_physical_playback_without_overwriting_child_pause() {
    for version in [290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.sound(b"group/", &[]);
        fixture.file(b"group/voice", b"tone");
        fixture.sound(b"group/voice", &[(b"LOOP", 1), (b"PLAY", 1)]);
        fixture.wait(40);
        fixture.sound(b"group/", &[(b"PAUSE", 1)]);
        fixture.wait(100);
        fixture.query(b"group/voice", b"PLAY");
        fixture.query(b"group/voice", b"PAUSE");
        fixture.query(b"group/voice", b"TIME");
        fixture.query(b"group/", b"PAUSE");
        fixture.sound(b"group/", &[(b"PAUSE", 0)]);
        fixture.wait(20);
        fixture.query(b"group/voice", b"TIME");
        fixture.command(1, &[(b"ID", string(b"group/"), 3)]);
        fixture.query(b"group/voice", b"EXIST");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, lines(&[1, 0, 40, 1, 60, 0]), "{version}");
    }
}

#[test]
fn child_sound_resume_waits_for_ancestor_enable_and_pause() {
    for version in [290, 481, 500, 555] {
        for disabled in [false, true] {
            for unblock in [false, true] {
                let mut fixture = Fixture::new(version);
                fixture.sound(b"group/", &[]);
                fixture.file(b"group/voice", b"tone");
                fixture.sound(
                    b"group/voice",
                    &[
                        (b"START", 17),
                        (b"RESTART", 73),
                        (b"END", 341),
                        (b"PLAY", 1),
                    ],
                );
                fixture.wait(20);
                fixture.query(b"group/voice", b"TIME");
                if disabled {
                    fixture.sound(b"group/voice", &[(b"PAUSE", 1)]);
                    fixture.sound(b"group/", &[(b"E", 0)]);
                } else {
                    fixture.sound(b"group/", &[(b"PAUSE", 1)]);
                }
                fixture.sound(b"group/voice", &[(b"PAUSE", 0)]);
                fixture.wait(40);
                for field in [b"PLAY".as_slice(), b"PAUSE", b"TIME"] {
                    fixture.query(b"group/voice", field);
                }
                if unblock {
                    if disabled {
                        fixture.sound(b"group/", &[(b"E", 1)]);
                        fixture.sound(b"group/voice", &[(b"PAUSE", 0)]);
                    } else {
                        fixture.sound(b"group/", &[(b"PAUSE", 0)]);
                    }
                    fixture.wait(20);
                    fixture.query(b"group/voice", b"TIME");
                }
                let mut host = Recording::default();
                assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
                // 17 ms start + 20 ms playback = 37; a blocked resume adds 0.
                // Once allowed, another 20 ms reaches 57, independently of END.
                assert_eq!(
                    host.lines,
                    lines(if unblock {
                        &[37, 1, 0, 37, 57]
                    } else {
                        &[37, 1, 0, 37]
                    }),
                    "{version}/{disabled}/{unblock}"
                );
                assert_eq!(host.prepared, 1 + usize::from(unblock));
            }
        }
    }
}

#[test]
fn speed_is_a_noop_but_occupies_only_the_versions_native_queue() {
    for (version, capacity) in [
        (247, 256),
        (290, 2048),
        (481, 1024),
        (500, 1024),
        (555, 1024),
    ] {
        let mut standalone = Fixture::new(version);
        standalone.file(b"voice", b"tone");
        standalone.sound(b"voice", &[(b"SPEED", 173)]);
        standalone.wait(20);
        standalone.query(b"voice", b"PITCH");
        let mut host = Recording::default();
        assert_eq!(standalone.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, lines(&[256]), "{version}");
        assert_eq!(host.prepared, 0);

        for count in [capacity - 1, capacity] {
            let mut fixture = Fixture::new(version);
            fixture.file(b"voice", b"tone");
            for _ in 0..count {
                fixture.sound(b"voice", &[(b"SPEED", 173)]);
            }
            fixture.query(b"voice", b"PITCH");
            let mut host = Recording::default();
            let result = fixture.run(&mut host);
            if count == capacity && matches!(version, 290 | 481 | 555) {
                assert!(
                    matches!(
                        result.unwrap_err().fault,
                        Fault::Invalid("sound queue full")
                    ),
                    "{version}/{count}"
                );
            } else {
                assert_eq!(result.unwrap(), Stop::End, "{version}/{count}");
                assert_eq!(host.lines, lines(&[256]), "{version}/{count}");
            }
            // At most 2 virtual ms elapse, before the 3/20 ms worker can run.
            assert_eq!(host.prepared, 0);
        }
    }
}

#[test]
fn missing_and_invalid_files_follow_different_paths_and_late_failure_keeps_ready_state() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(b"voice", &[(b"PLAY", 1)]);
        fixture.file(b"voice", b"missing");
        for field in [b"EXIST".as_slice(), b"PLAY", b"TOTALTIME"] {
            fixture.query(b"voice", field);
        }
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, lines(&[1, 0, 500]), "{version}");

        let mut invalid = Fixture::new(version);
        invalid.file(b"voice", b"broken");
        invalid.query(b"voice", b"EXIST");
        invalid.query(b"voice", b"PLAY");
        let mut host = Recording::default();
        if version == 555 {
            assert_eq!(invalid.run(&mut host).unwrap(), Stop::End);
            assert_eq!(host.lines, lines(&[1, 0]));
        } else {
            assert!(matches!(
                invalid.run(&mut host).unwrap_err().fault,
                crate::vm::Fault::Invalid("sound decoding")
            ));
        }

        let mut late = Fixture::new(version);
        late.file(b"voice", b"late-bad");
        late.sound(b"voice", &[(b"PLAY", 1)]);
        late.query(b"voice", b"EXIST");
        late.query(b"voice", b"PLAY");
        late.query(b"voice", b"END");
        let mut host = Recording::default();
        if version == 555 {
            assert_eq!(late.run(&mut host).unwrap(), Stop::End);
            assert_eq!(host.lines, lines(&[1, 0, 500]));
        } else {
            assert!(matches!(
                late.run(&mut host).unwrap_err().fault,
                crate::vm::Fault::Invalid("sound decoding")
            ));
        }
    }
}

#[test]
fn unsupported_sound_resource_kinds_are_fatal_even_when_codec_errors_are_recoverable() {
    for version in [247, 290, 481, 500, 555] {
        for (file, kind) in [
            (b"unsupported".as_slice(), 0),
            (b"broken", 1),
            (b"broken-wav", 2),
        ] {
            let mut fixture = Fixture::new(version);
            fixture.file(b"voice", file);
            for field in [b"FILETYPE".as_slice(), b"EXIST", b"PLAY"] {
                fixture.query(b"voice", field);
            }
            let mut host = Recording::default();
            if version == 555 && kind != 0 {
                assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
                assert_eq!(host.lines, lines(&[kind, 1, 0]));
            } else {
                assert!(
                    matches!(
                        fixture.run(&mut host).unwrap_err().fault,
                        crate::vm::Fault::Invalid(_)
                    ),
                    "{version}/{kind}"
                );
            }
            assert_eq!((host.assets, host.prepared), (1, 0));
        }
    }
}

#[test]
fn failed_sound_source_blocks_file_and_play_until_node_removal() {
    fn inspect(fixture: &mut Fixture) {
        for field in [
            b"FILE".as_slice(),
            b"FILETYPE",
            b"EXIST",
            b"PLAY",
            b"TOTALTIME",
            b"END",
            b"TIME",
            b"CHANNEL",
            b"BIT",
            b"SAMPLING",
            b"CODEC",
        ] {
            fixture.query(b"voice", field);
        }
    }
    fn failed(expected: &mut Vec<Vec<u8>>, filename: &[u8], kind: i64) {
        expected.push(filename.to_vec());
        expected.extend(lines(&[kind, 1, 0, 0, 0, 0, 0, 0, 0, 0]));
    }
    for (bad, filename, kind) in [
        (b"broken".as_slice(), b"audio/broken.ogg".as_slice(), 1),
        (b"broken-wav".as_slice(), b"audio/broken.wav".as_slice(), 2),
    ] {
        let mut fixture = Fixture::new(555);
        let mut expected = Vec::<Vec<u8>>::new();
        fixture.file(b"voice", bad);
        inspect(&mut fixture);
        failed(&mut expected, filename, kind);

        fixture.file(b"voice", b"missing");
        inspect(&mut fixture);
        failed(&mut expected, filename, kind);

        // A found replacement updates its filename/type, but the old source
        // allocation makes the native loader return -1010 before metadata.
        fixture.file(b"voice", b"tone44k");
        inspect(&mut fixture);
        failed(&mut expected, b"audio/tone44k.wav", 2);
        fixture.sound(b"voice", &[(b"PLAY", 1)]);
        inspect(&mut fixture);
        failed(&mut expected, b"audio/tone44k.wav", 2);
        fixture.file(b"voice", b"broken");
        inspect(&mut fixture);
        failed(&mut expected, b"audio/broken.ogg", 1);

        fixture.command(1, &[(b"ID", string(b"voice"), 3)]);
        fixture.file(b"voice", b"tone44k");
        fixture.sound(b"voice", &[(b"PLAY", 1)]);
        inspect(&mut fixture);
        expected.push(b"audio/tone44k.wav".to_vec());
        expected.extend(lines(&[2, 1, 1, 1000, 1000, 0, 2, 16, 44100, 0]));
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, expected, "{kind}");
        assert_eq!((host.assets, host.prepared), (5, 1));

        let mut fixture = Fixture::new(555);
        fixture.file(b"voice", bad);
        fixture.file(b"voice", b"unsupported");
        let mut host = Recording::default();
        assert!(matches!(
            fixture.run(&mut host).unwrap_err().fault,
            crate::vm::Fault::Invalid(_)
        ));
        assert_eq!((host.assets, host.prepared), (2, 0));
    }
}

#[test]
fn failed_sound_source_does_not_include_ready_buffer_prepare_errors() {
    let mut fixture = Fixture::new(555);
    fixture.file(b"voice", b"late-bad");
    for _ in 0..2 {
        fixture.sound(b"voice", &[(b"PLAY", 1)]);
        fixture.query(b"voice", b"PLAY");
        fixture.query(b"voice", b"END");
    }
    fixture.file(b"voice", b"tone44k");
    fixture.sound(b"voice", &[(b"PLAY", 1)]);
    fixture.query(b"voice", b"PLAY");
    fixture.query(b"voice", b"TOTALTIME");
    let mut host = Recording::default();
    assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
    assert_eq!(host.lines, lines(&[0, 500, 0, 500, 1, 1000]));
    assert_eq!((host.assets, host.prepared), (2, 3));
}

#[test]
fn failed_sound_source_includes_late_prepare_error_only_after_state_zero_reload() {
    let mut fixture = Fixture::new(555);
    fixture.file(b"voice", b"tone");
    fixture.sound(
        b"voice",
        &[(b"START", 17), (b"END", 341), (b"LOOP", 1), (b"PLAY", 1)],
    );
    fixture.wait(20);
    fixture.sound(b"voice", &[(b"PLAY", 0)]);
    fixture.wait(40);
    fixture.sound(b"voice", &[(b"PLAY", 1)]);
    for field in [b"PLAY".as_slice(), b"END", b"TOTALTIME"] {
        fixture.query(b"voice", field);
    }
    fixture.file(b"voice", b"tone44k");
    for field in [b"END".as_slice(), b"TOTALTIME", b"SAMPLING"] {
        fixture.query(b"voice", field);
    }
    fixture.sound(b"voice", &[(b"PLAY", 1)]);
    fixture.query(b"voice", b"PLAY");
    fixture.query(b"voice", b"END");
    fixture.command(1, &[(b"ID", string(b"voice"), 3)]);
    fixture.file(b"voice", b"tone44k");
    fixture.sound(b"voice", &[(b"PLAY", 1)]);
    for field in [b"PLAY".as_slice(), b"END", b"TOTALTIME", b"SAMPLING"] {
        fixture.query(b"voice", field);
    }
    let mut host = Recording {
        prepare_results: [true, false, true].into(),
        ..Recording::default()
    };
    assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
    // The state-0 reload installs valid 500 ms metadata before its late error.
    // A later FILE clears END but the occupied source blocks new metadata.
    assert_eq!(
        host.lines,
        lines(&[0, 500, 500, 0, 500, 1000, 0, 0, 1, 1000, 1000, 44100])
    );
    assert_eq!((host.assets, host.prepared), (3, 3));
}

#[test]
fn modern_missing_ids_skip_the_command_and_other_bad_operands_fault() {
    for version in [481, 500, 555] {
        // The original crashes on a missing ID. The VM skips SOUND, SOUNDEND
        // and SOUNDINFO, so the sound survives and LET keeps its value.
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.command(0, &[(b"PLAY", number(1), 1)]);
        fixture.command(1, &[]);
        fixture.command(
            6,
            &[(b"SET", reference(b'@', 1000), 1), (b"VALUE", number(7), 1)],
        );
        fixture.command(
            2,
            &[(b"EXIST", number(0), 1), (b"LET", reference(b'@', 1000), 1)],
        );
        fixture.command(4, &[(b"", reference(b'@', 1000), 1)]);
        fixture.query(b"voice", b"EXIST");
        fixture.query(b"voice", b"PLAY");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End, "{version}");
        assert_eq!(host.lines, lines(&[7, 1, 0]), "{version}");
        // An empty ID makes the original read the byte before its argument
        // buffer, so its name depends on heap contents. The VM faults.
        let mut fixture = Fixture::new(version);
        fixture.command(0, &[(b"ID", string(b""), 3)]);
        let error = fixture.run(&mut Recording::default()).unwrap_err();
        assert!(matches!(
            error.fault,
            crate::vm::Fault::Invalid("empty modern sound ID")
        ));
    }
    // A literal LET can inherit a stale native expression target. This VM
    // deliberately faults rather than modeling that expression-global latch.
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.command(
            2,
            &[
                (b"ID", string(b"voice"), 3),
                (b"END", number(0), 1),
                (b"LET", number(73), 1),
            ],
        );
        assert!(fixture.run(&mut Recording::default()).is_err(), "{version}");
    }
}

fn state_for_sound<'a>(program: &Program<'a>, version: u32) -> State<'a> {
    State {
        movie: crate::vm::movie::MovieRuntime::new(version, Default::default()),
        labels: HashMap::new(),
        folded_labels: HashMap::new(),
        declarations: crate::vm::storage::Declarations::new(program.variables, None).unwrap(),
        layout: crate::ybn::registers(version).unwrap(),
        precision: crate::x87::Precision::main_thread(version),
        rules: crate::vm::value::NumericRules::for_version(version),
        texture_backend: version != 500,
        text_files: Default::default(),
        paths: None,
        calendar: None,
        menus: None,
        saves: Default::default(),
        sound: super::Sound::new(version, true, None).unwrap(),
        word_buffer: Default::default(),
        native_text: crate::vm::NativeTextState::for_version(version).unwrap(),
        text_input_frame: None,
        text_stop: None,
        random: crate::vm::random::Mt19937::new(1),
        shared: HashMap::new(),
        runtime_variables: matches!(version, 481 | 555)
            .then(crate::vm::storage::RuntimeVariables::default),
        local_defaults: HashMap::new(),
        frame: Default::default(),
        clock_ms: 0,
        presented_at: 0,
        clocks: crate::vm::Clocks::new(version),
        live: None,
        keys: HashMap::new(),
        pending_click: None,
        current: crate::vm::Task {
            name: Bytes::Borrowed(b"SYSTEM"),
            enabled: true,
            active: true,
            priority: 1,
            text_line: 0,
            next_voice: 0,
            source_line: 0,
            position_state: [0; 2],
            text_wait: false,
        },
        task_arguments: Default::default(),
        task_visited: false,
        scheduler: Default::default(),
        callers: Vec::new(),
    }
}

fn execute_sound<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    index: usize,
    host: &mut impl Host,
) -> Result<(), Fault> {
    let script = &program.scripts[&1];
    let instruction = &script.instructions()[index];
    super::execute(
        program,
        state,
        &Operands {
            script,
            id: 1,
            command: &program.commands.commands[usize::from(instruction.opcode)],
            args: script.arguments(instruction),
        },
        host,
    )
}

fn slot_zero() -> Variables<'static> {
    Variables {
        variables: vec![Variable {
            scope: VariableScope::Global,
            extension: 0,
            script_id: 1,
            slot: 0,
            dimensions: vec![2, 8],
            initial: VariableInitial::Integer(0),
        }],
    }
}

#[test]
fn sound_info_default_result_writes_raw_slot_zero_and_keeps_query_side_effects() {
    for version in [247, 290, 481, 500, 555] {
        for floating in [false, true] {
            let mut fixture = Fixture::new(version);
            fixture.file(b"voice", b"tone44k");
            fixture.sound(b"voice", &[(b"END", 73), (b"LOOP", 0), (b"PLAY", 1)]);
            for (id, selector) in [
                (b"voice".as_slice(), Some(b"END".as_slice())),
                (b"voice", None),
                (b"missing", Some(b"END")),
                (b"voice", Some(b"DATALEFT")),
                (b"voice", Some(b"DATARIGHT")),
                (b"voice", Some(b"FILE")),
            ] {
                let mut fields = vec![(b"ID".as_slice(), string(id), 3)];
                fields.extend(selector.map(|field| (field, number(0), 1)));
                fixture.command(2, &fields);
            }
            fixture.with_program(|source| {
                let mut variables = slot_zero();
                if floating {
                    variables.variables[0].initial = VariableInitial::Float(0.0);
                }
                let program = Program {
                    scripts: source.scripts,
                    commands: source.commands,
                    labels: source.labels,
                    variables: &variables,
                    script_index: None,
                };
                let mut state = state_for_sound(&program, version);
                let mut host = Recording::default();
                let numeric = |value: i64| {
                    if floating {
                        Value::Float(value as f64)
                    } else {
                        Value::Integer(value)
                    }
                };
                program
                    .variable_mut(&mut state, 1, 0)
                    .unwrap()
                    .write_flat(0, numeric(191))
                    .unwrap();
                for index in 0..2 {
                    execute_sound(&program, &mut state, index, &mut host).unwrap();
                }
                let samples = if matches!(version, 481 | 555) {
                    [723, 710]
                } else {
                    [176400, 176400]
                };
                for (index, expected) in [73, 73, 0, samples[0], samples[1]].into_iter().enumerate()
                {
                    execute_sound(&program, &mut state, index + 2, &mut host).unwrap();
                    // Ordinary @0 reads the calendar. Inspect the YSVR shadow.
                    assert_eq!(
                        program
                            .variable_mut(&mut state, 1, 0)
                            .unwrap()
                            .flat_value(0),
                        &numeric(expected),
                        "{version}/{floating}/{index}"
                    );
                }
                assert_eq!(host.samples, usize::from(matches!(version, 481 | 555)) * 2);
                assert!(matches!(
                    execute_sound(&program, &mut state, 7, &mut host),
                    Err(Fault::Invalid("sound result type"))
                ));
                assert_eq!(
                    program
                        .variable_mut(&mut state, 1, 0)
                        .unwrap()
                        .flat_value(0),
                    &numeric(samples[1])
                );
            });
        }
    }
}

#[test]
fn sound_info_default_result_without_slot_zero_discards_after_queries() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone44k");
        fixture.sound(b"voice", &[(b"PLAY", 1)]);
        for selector in [b"END".as_slice(), b"FILE", b"DATALEFT", b"DATARIGHT"] {
            fixture.command(2, &[(b"ID", string(b"voice"), 3), (selector, number(0), 1)]);
        }
        fixture.command(2, &[(b"ID", string(b"missing"), 3), (b"END", number(0), 1)]);
        fixture.command(2, &[(b"ID", string(b"voice"), 3)]);
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End, "{version}");
        assert!(host.lines.is_empty());
        assert_eq!(host.samples, usize::from(matches!(version, 481 | 555)) * 2);
    }
}

#[test]
fn sound_info_default_string_result_uses_typed_neutral_for_missing_nodes() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.command(2, &[(b"ID", string(b"voice"), 3), (b"FILE", number(0), 1)]);
        fixture.command(2, &[(b"ID", string(b"voice"), 3)]);
        fixture.command(
            2,
            &[(b"ID", string(b"missing"), 3), (b"TIME", number(0), 1)],
        );
        fixture.command(2, &[(b"ID", string(b"voice"), 3), (b"TIME", number(0), 1)]);
        fixture.with_program(|source| {
            let mut variables = slot_zero();
            variables.variables[0].initial = VariableInitial::StringExpression(&[]);
            let program = Program {
                scripts: source.scripts,
                commands: source.commands,
                labels: source.labels,
                variables: &variables,
                script_index: None,
            };
            let mut state = state_for_sound(&program, version);
            let mut host = Recording::default();
            program
                .variable_mut(&mut state, 1, 0)
                .unwrap()
                .write_flat(0, Value::String(Bytes::Borrowed(b"keep")))
                .unwrap();
            execute_sound(&program, &mut state, 0, &mut host).unwrap();
            for (index, expected) in [b"audio/tone.wav".as_slice(), b"audio/tone.wav", b""]
                .into_iter()
                .enumerate()
            {
                execute_sound(&program, &mut state, index + 1, &mut host).unwrap();
                assert_eq!(
                    program
                        .variable_mut(&mut state, 1, 0)
                        .unwrap()
                        .flat_value(0)
                        .clone()
                        .string()
                        .unwrap()
                        .get(),
                    expected,
                    "{version}/{index}"
                );
            }
            // TIME really returns numeric zero here. It is not a neutral write.
            assert!(matches!(
                execute_sound(&program, &mut state, 4, &mut host),
                Err(Fault::Invalid("sound result type"))
            ));
            assert!(
                program
                    .variable_mut(&mut state, 1, 0)
                    .unwrap()
                    .flat_value(0)
                    .clone()
                    .string()
                    .unwrap()
                    .get()
                    .is_empty()
            );
        });
    }
}

#[test]
fn sound_info_results_reach_single_first_and_float_cells() {
    for version in [247, 290, 481, 500, 555] {
        for dimensions in [vec![], vec![1], vec![3]] {
            for floating in [false, true] {
                Fixture::new(version).with_program(|source| {
                    let mut variables = slot_zero();
                    variables.variables[0].dimensions = dimensions.clone();
                    if floating {
                        variables.variables[0].initial = VariableInitial::Float(0.0);
                    }
                    let program = Program {
                        scripts: source.scripts,
                        commands: source.commands,
                        labels: source.labels,
                        variables: &variables,
                        script_index: None,
                    };
                    let mut state = state_for_sound(&program, version);
                    let numeric = |value: i64| {
                        if floating {
                            Value::Float(value as f64)
                        } else {
                            Value::Integer(value)
                        }
                    };
                    let mut check = |output: Option<&(_, u8)>, value, expected| {
                        super::write_result(&program, &mut state, 1, output, value).unwrap();
                        assert_eq!(
                            program
                                .variable_mut(&mut state, 1, 0)
                                .unwrap()
                                .flat_value(0),
                            &numeric(expected),
                            "{version}/{dimensions:?}/{floating}"
                        );
                    };
                    check(None, Some(Value::Integer(191)), 191);
                    check(None, None, 0);
                    if dimensions.is_empty() {
                        return;
                    }
                    let output = (
                        crate::vm::Place {
                            prefix: b'@',
                            slot: 0,
                            selection: crate::vm::Selection::Cell(vec![0]),
                        },
                        if floating { 2 } else { 1 },
                    );
                    check(Some(&output), Some(Value::Integer(73)), 73);
                    check(Some(&output), None, 0);
                });
            }
        }
    }
}

#[test]
fn a_live_clock_starts_counting_at_its_first_update() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone44k");
        fixture.sound(b"voice", &[(b"PLAY", 1)]);
        fixture.with_program(|source| {
            let program = Program {
                scripts: source.scripts,
                commands: source.commands,
                labels: source.labels,
                variables: source.variables,
                script_index: None,
            };
            let mut state = state_for_sound(&program, version);
            let mut host = Recording::default();
            let name = super::names::normalize(version, b"voice", None).unwrap();
            let mut live = crate::vm::realtime::Live::new(version, &[0; 37 + 256]).unwrap();
            live.time.system_ms = 5_000_000;
            state.live = Some(live);
            super::advance(&mut state, &mut host).unwrap();
            // The private leaf has not played since the system started.
            let root: &[u8] = if version == 247 {
                b"YU-RIS_SYSTEM_MUTE_999999999"
            } else {
                b"ROOT"
            };
            let runtime = &mut state.sound.runtime;
            assert_eq!(runtime.query(root, b"LOOPCOUNT", &mut host).unwrap(), 0);
            assert_eq!(runtime.query(root, b"TIME", &mut host).unwrap(), 0);
            for index in 0..2 {
                execute_sound(&program, &mut state, index, &mut host).unwrap();
            }
            let mut time = |state: &mut _, ms: i64| {
                let state: &mut crate::vm::State = state;
                state.live.as_mut().unwrap().time.system_ms = 5_000_000 + ms;
                super::advance(state, &mut host).unwrap();
                state
                    .sound
                    .runtime
                    .query(&name, b"TIME", &mut host)
                    .unwrap()
            };
            let first = time(&mut state, 100);
            assert!((0..=100).contains(&first), "{version}: {first}");
            assert_eq!(time(&mut state, 200), first + 100, "{version}");
            // Polls in a live run do not move the clock.
            for _ in 0..1000 {
                super::work(&mut state);
            }
            assert_eq!(time(&mut state, 200), first + 100, "{version}");
        });
    }
}

#[test]
fn sound_info_result_bounds_are_ignored_before_type_checks() {
    for version in [247, 290, 481, 500, 555] {
        for dimensions in [vec![16], vec![2, 8]] {
            Fixture::new(version).with_program(|source| {
                let mut variables = slot_zero();
                variables.variables[0].dimensions = dimensions.clone();
                let program = Program {
                    scripts: source.scripts,
                    commands: source.commands,
                    labels: source.labels,
                    variables: &variables,
                    script_index: None,
                };
                let mut state = state_for_sound(&program, version);
                program
                    .variable_mut(&mut state, 1, 0)
                    .unwrap()
                    .write_flat(0, Value::Integer(73))
                    .unwrap();
                let cells = if dimensions.len() == 1 {
                    vec![vec![-1], vec![16], vec![23]]
                } else {
                    vec![vec![-1, 0], vec![2, 0], vec![3, 0]]
                };
                for indices in cells {
                    let place = crate::vm::Place {
                        prefix: b'@',
                        slot: 0,
                        selection: crate::vm::Selection::Cell(indices.clone()),
                    };
                    for value in [Value::Integer(191), Value::String(Bytes::Borrowed(b"file"))] {
                        super::write(&program, &mut state, 1, &place, 1, value).unwrap();
                        assert_eq!(
                            program
                                .variable_mut(&mut state, 1, 0)
                                .unwrap()
                                .flat_value(0),
                            &Value::Integer(73),
                            "{version}/{indices:?}"
                        );
                    }
                }
                if dimensions.len() == 2 {
                    let place = crate::vm::Place {
                        prefix: b'@',
                        slot: 0,
                        selection: crate::vm::Selection::Cell(vec![0, 8]),
                    };
                    assert!(matches!(
                        super::write(&program, &mut state, 1, &place, 1, Value::Integer(191)),
                        Err(Fault::Index { .. })
                    ));
                    let wrong_rank = crate::vm::Place {
                        selection: crate::vm::Selection::Cell(vec![16]),
                        ..place
                    };
                    assert!(matches!(
                        super::write(&program, &mut state, 1, &wrong_rank, 1, Value::Integer(191)),
                        Err(Fault::Invalid("array rank or scalar reference"))
                    ));
                }
            });
        }
    }
}

#[test]
fn sound_names_preserve_native_colons_dots_spaces_separators_and_cp932_bytes() {
    for version in [247, 290, 481, 500, 555] {
        let prefix = if version == 247 {
            b"".as_slice()
        } else {
            b"S0/"
        };
        for (source, tail) in [
            (b"/x".as_slice(), b"x".as_slice()),
            (b"with space", b"with space"),
            (b"a//b", b"a//b"),
            (b"a/b/../c", b"a/c"),
            (b"a/./b", if version == 247 { b"a/./b" } else { b"a/b" }),
            (b"a\\b", b"a\\b"),
            (b"\x81\x5c/b", b"\x81\x5c/b"),
        ] {
            let name = super::names::normalize(version, source, None).unwrap();
            assert_eq!(name, [prefix, tail].concat(), "{version}/{source:?}");
        }
        for source in [b":x".as_slice(), b":/x"] {
            assert_eq!(
                super::names::normalize(version, source, None).unwrap(),
                b"x"
            );
        }
        let empty_names: &[&[u8]] = if version == 247 {
            &[b"", b"/", b":", b":/"]
        } else {
            &[b":", b":/"]
        };
        for source in empty_names {
            let name = super::names::normalize(version, source, None).unwrap();
            assert!(name.is_empty(), "{version}/{source:?}");
        }
        assert!(super::names::normalize(version, b"a./with space", None).is_err());
    }
}

#[test]
fn sound_names_never_split_double_byte_characters() {
    use super::names::{normalize, parents};
    for version in [247, 290, 481, 500, 555] {
        let name = |source: &[u8]| normalize(version, source, None);
        // A slash after a lead byte is no separator, so nothing looks at the
        // spaces.
        assert!(name(b" \x83/").is_ok());
        for source in [b"a/ ".as_slice(), b"\x83A/ ", b" /"] {
            assert!(name(source).is_err(), "{version}/{source:?}");
        }
        // Here the original reads past the end of the name.
        assert_eq!(name(b":\x83").unwrap(), b"\x83");
        assert_eq!(name(b":x/\x83").unwrap(), b"x/\x83");
        assert_eq!(name(b":\x83A/../x").unwrap(), b"x");
        assert_eq!(name(b":\x83/../x").unwrap(), b"\x83/../x");
        assert_eq!(name(b":aa/bb//../x").unwrap(), b"aa/x");
        assert_eq!(name(b":aa///bb///../x").unwrap(), b"aa/x");
        assert_eq!(name(b":a\0b").unwrap(), b"a");
    }
    assert!(normalize(290, b"", None).is_ok());
    let parents = |name| parents(name).map(<[u8]>::to_vec).collect::<Vec<_>>();
    assert_eq!(parents(b"/x"), [b"/"]);
    assert_eq!(parents(b"a/b/"), [b"a/"]);
    assert_eq!(parents(b"\x83A/x"), [b"\x83A/"]);
    assert_eq!(parents(b"x/\x83"), [b"x/"]);
    assert_eq!(parents(b"\x83/x"), [] as [&[u8]; 0]);
    assert_eq!(parents(b"x/\x83/"), [b"x/"]);
}

#[test]
fn sound_names_keep_the_byte_that_parent_components_stop_at() {
    for version in [247, 290, 481, 500, 555] {
        let name = |source: &[u8]| super::names::normalize(version, source, None).unwrap();
        let current: &[u8] = if version == 247 { b"" } else { b"S" };
        // The path is cut to nothing, but its first byte stays in the buffer.
        for source in [b"../".as_slice(), b"../../", b"/../"] {
            assert_eq!(name(source), current, "{version}/{source:?}");
        }
        assert_eq!(name(b":voice/../"), b"v");
        assert_eq!(name(b":voice/x/../../"), b"v");
        // Anything that follows overwrites it.
        assert_eq!(name(b":voice/../x"), b"x");
        assert_eq!(name(b":voice/../x/"), b"x/");
        // One component is left.
        assert_eq!(name(b":voice/x/../"), b"voice/");
    }
}

#[test]
fn reserved_root_uses_each_versions_private_silent_wave_without_host_asset_access() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.query(b":ROOT", b"EXIST");
        if version != 247 {
            for field in [
                b"FILE".as_slice(),
                b"FILETYPE",
                b"PLAY",
                b"VOLUME",
                b"TOTALTIME",
                b"CHANNEL",
                b"BIT",
                b"SAMPLING",
                b"LOOP",
                b"LOOPCOUNT",
                b"DATALEFT",
                b"DATARIGHT",
            ] {
                fixture.query(b":ROOT", field);
            }
        }
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        if version == 247 {
            assert_eq!(host.lines, lines(&[0]));
        } else {
            let old = matches!(version, 290 | 500);
            let mut expected = lines(&[1]);
            expected.push(b" ".to_vec());
            expected.extend(lines(&[
                2,
                1,
                2,
                if old { 10 } else { 500 },
                if old { 2 } else { 1 },
                if old { 16 } else { 8 },
                if old { 44100 } else { 8000 },
                0,
                0,
                if old { 176400 } else { 0 },
                if old { 176400 } else { 0 },
            ]));
            assert_eq!(host.lines, expected, "{version}");
        }
        assert_eq!((host.assets, host.prepared), (0, 0));
    }
}

#[test]
fn private_sound_uid_initializes_the_named_247_mute() {
    let id = private_sound_id(247);
    let mut fixture = Fixture::new(247);
    query_sound_metadata(&mut fixture, id);
    for field in [b"LOOP".as_slice(), b"LOOPCOUNT", b"DATALEFT", b"DATARIGHT"] {
        fixture.query(id, field);
    }
    let mut host = Recording::default();
    assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
    let mut expected = metadata_lines(b" ", &[2, 1, 1, 2, 10, 10, 2, 16, 44100]);
    expected.extend(lines(&[0, 0, 176400, 176400]));
    assert_eq!(host.lines, expected);
    assert_eq!((host.assets, host.prepared), (0, 0));

    let mut fixture = Fixture::new(247);
    fixture.query(id, b"EXIST");
    let mut host = Recording {
        disabled: true,
        ..Recording::default()
    };
    assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
    assert_eq!(host.lines, lines(&[0]));
}

#[test]
fn private_sound_uid_keeps_wave_source_across_files_but_not_node_deletion() {
    for version in [290, 481, 500, 555, 247] {
        let id = private_sound_id(version);
        let old = matches!(version, 247 | 290 | 500);
        let (total, channels, bits, rate) = if old {
            (10, 2, 16, 44100)
        } else {
            (500, 1, 8, 8000)
        };
        let mut values = vec![2, 1, 0, 2, total, total, channels, bits, rate];
        if matches!(version, 481 | 555) {
            values.push(0);
        }
        let mut fixture = Fixture::new(version);
        let mut expected = Vec::new();
        fixture.file(id, b"missing");
        query_sound_metadata(&mut fixture, id);
        expected.extend(metadata_lines(b"", &values));
        fixture.file(id, b"tone44k");
        query_sound_metadata(&mut fixture, id);
        expected.extend(metadata_lines(b"audio/tone44k.wav", &values));
        // The resource kind is WAV even when its external header is bad.
        // A private UID still loads its own valid RIFF bytes.
        fixture.file(id, b"broken-wav");
        query_sound_metadata(&mut fixture, id);
        expected.extend(metadata_lines(b"audio/broken.wav", &values));
        fixture.sound(id, &[(b"PLAY", 1)]);
        fixture.wait(20);
        query_sound_metadata(&mut fixture, id);
        values[2] = 1;
        expected.extend(metadata_lines(b"audio/broken.wav", &values));
        fixture.command(1, &[(b"ID", string(id), 3)]);
        fixture.file(id, b"tone44k");
        fixture.sound(id, &[(b"PLAY", 1)]);
        fixture.wait(20);
        query_sound_metadata(&mut fixture, id);
        let mut ordinary = vec![2, 1, 1, 256, 1000, 1000, 2, 16, 44100];
        if matches!(version, 481 | 555) {
            ordinary.push(0);
        }
        expected.extend(metadata_lines(b"audio/tone44k.wav", &ordinary));
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, expected, "{version}");
        assert_eq!((host.assets, host.prepared), (4, 1));
    }
}

#[test]
fn private_sound_uid_uses_real_ogg_only_in_247() {
    for version in [555, 290, 481, 500, 247] {
        let id = private_sound_id(version);
        let mut unsupported = Fixture::new(version);
        unsupported.file(id, b"unsupported");
        let mut host = Recording::default();
        assert!(matches!(
            unsupported.run(&mut host).unwrap_err().fault,
            crate::vm::Fault::Invalid(_)
        ));

        let mut fixture = Fixture::new(version);
        fixture.file(id, b"vorbis");
        let mut expected = Vec::new();
        if version == 555 {
            let mut values = vec![1, 1, 0, 2, 500, 0, 1, 8, 8000, 0];
            for play in [false, true] {
                if play {
                    fixture.sound(id, &[(b"PLAY", 1)]);
                }
                query_sound_metadata(&mut fixture, id);
                fixture.query(id, b"TIME");
                expected.extend(metadata_lines(b"audio/tone.ogg", &values));
                expected.extend(lines(&[0]));
            }
            // The failed private Ogg source also blocks a later WAV reload.
            fixture.file(id, b"tone44k");
            values[0] = 2;
            for play in [false, true] {
                if play {
                    fixture.sound(id, &[(b"PLAY", 1)]);
                }
                query_sound_metadata(&mut fixture, id);
                fixture.query(id, b"TIME");
                expected.extend(metadata_lines(b"audio/tone44k.wav", &values));
                expected.extend(lines(&[0]));
            }
            fixture.command(1, &[(b"ID", string(id), 3)]);
            fixture.file(id, b"vorbis");
            fixture.sound(id, &[(b"PLAY", 1)]);
            fixture.wait(20);
            query_sound_metadata(&mut fixture, id);
            expected.extend(metadata_lines(
                b"audio/tone.ogg",
                &[1, 1, 1, 256, 500, 500, 2, 16, 1000, 1],
            ));
        } else if version == 247 {
            fixture.sound(id, &[(b"PLAY", 1)]);
            fixture.wait(20);
            query_sound_metadata(&mut fixture, id);
            expected.extend(metadata_lines(
                b"audio/tone.ogg",
                &[1, 1, 1, 2, 500, 500, 2, 16, 1000],
            ));
            fixture.file(id, b"broken-wav");
            fixture.sound(id, &[(b"PLAY", 1)]);
            fixture.wait(20);
            query_sound_metadata(&mut fixture, id);
            expected.extend(metadata_lines(
                b"audio/broken.wav",
                &[2, 1, 1, 2, 10, 10, 2, 16, 44100],
            ));
        }
        let mut host = Recording::default();
        if matches!(version, 290 | 481 | 500) {
            assert!(matches!(
                fixture.run(&mut host).unwrap_err().fault,
                crate::vm::Fault::Invalid(_)
            ));
            assert_eq!((host.assets, host.prepared), (1, 0));
        } else {
            assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
            assert_eq!(host.lines, expected, "{version}");
            assert_eq!(
                (host.assets, host.prepared),
                (if version == 555 { 3 } else { 2 }, 1)
            );
        }
    }
}

#[test]
fn group_pause_and_own_pause_use_different_native_fade_gates() {
    for version in [290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.sound(b"group/", &[]);
        fixture.file(b"group/child", b"tone");
        fixture.file(b"own", b"tone");
        for id in [b"group/child".as_slice(), b"own"] {
            fixture.sound(id, &[(b"VOLUME", 173), (b"FADE", 200), (b"PLAY", 1)]);
        }
        fixture.wait(40);
        fixture.sound(b"group/", &[(b"PAUSE", 1)]);
        fixture.sound(b"own", &[(b"PAUSE", 1)]);
        fixture.wait(100);
        fixture.query(b"group/child", b"VOLUME");
        fixture.query(b"own", b"VOLUME");
        fixture.query(b"group/child", b"PAUSE");
        fixture.query(b"own", b"PAUSE");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, lines(&[120, 34, 0, 1]), "{version}");
    }
}

#[test]
fn playing_again_retargets_fade_without_seeking_and_stopped_replay_starts_at_zero() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(
            b"voice",
            &[(b"LOOP", 1), (b"START", 17), (b"END", 341), (b"PLAY", 1)],
        );
        fixture.wait(40);
        fixture.sound(
            b"voice",
            &[
                (b"START", 91),
                (b"PLAY", 1),
                (b"FADE", 11),
                (b"VOLUME", 173),
            ],
        );
        fixture.query(b"voice", b"START");
        fixture.query(b"voice", b"TIME");
        fixture.sound(b"voice", &[(b"PLAY", 0)]);
        fixture.wait(40);
        fixture.sound(b"voice", &[(b"PLAY", 1)]);
        fixture.query(b"voice", b"START");
        fixture.query(b"voice", b"TIME");
        fixture.query(b"voice", b"END");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, lines(&[91, 57, 0, 0, 500]), "{version}");
        assert_eq!(host.prepared, 2);
    }
}

#[test]
fn play_during_fade_out_obeys_each_versions_retry_ack_and_target_rules() {
    for (version, retry_555) in [
        (247, false),
        (290, false),
        (481, false),
        (500, false),
        (555, false),
        (555, true),
    ] {
        for play_again in [false, true] {
            let mut fixture = Fixture::new(version);
            fixture.file(b"voice", b"tone");
            fixture.sound(b"voice", &[(b"LOOP", 1), (b"PLAY", 1), (b"VOLUME", 173)]);
            fixture.wait(20);
            fixture.sound(b"voice", &[(b"PLAY", 0), (b"FADE", 1000)]);
            fixture.sound(b"voice", &[(b"PLAY", 1)]);
            if play_again {
                fixture.sound(b"voice", &[(b"PLAY", 1)]);
                fixture.wait(20);
            }
            fixture.query(b"voice", b"PLAY");
            if play_again {
                fixture.query(b"voice", b"VOLUME");
            }
            let mut host = Recording {
                retry_555,
                ..Recording::default()
            };
            assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
            // State 4 PLAY releases the buffer. The selected dispatcher can
            // acknowledge it or retry before synchronous PLAY returns.
            // Old versions retain target 0; modern versions swap in origin 173.
            let expected = if play_again {
                lines(&[1, if version <= 290 { 0 } else { 173 }])
            } else {
                lines(&[i64::from(version != 555 || retry_555)])
            };
            assert_eq!(host.lines, expected, "{version}/{retry_555}/{play_again}");
            assert_eq!(host.play_retry_reads.get(), 1);
            assert_eq!(
                host.prepared,
                if !play_again && version == 555 && !retry_555 {
                    1
                } else {
                    2
                }
            );
        }
    }
}

#[test]
fn negative_start_keeps_signed_time_and_virtual_padding_before_source_pcm() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(b"voice", &[(b"LOOP", 1), (b"START", -17), (b"PLAY", 1)]);
        fixture.query(b"voice", b"START");
        fixture.query(b"voice", b"TIME");
        fixture.query(b"voice", b"DATALEFT");
        fixture.wait(20);
        fixture.query(b"voice", b"TIME");
        fixture.query(b"voice", b"DATALEFT");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        let old = matches!(version, 247 | 290 | 500);
        assert_eq!(
            host.lines,
            lines(&[
                -17,
                -17,
                if old { 4000 } else { 0 },
                3,
                if old { 4000 } else { 684 }
            ]),
            "{version}"
        );
    }
}

#[test]
fn ready_sound_start_at_or_beyond_end_resets_only_in_modern_versions() {
    for version in [247, 290, 481, 500, 555] {
        for start in [100, 200] {
            let mut fixture = Fixture::new(version);
            fixture.file(b"voice", b"vorbis-long");
            fixture.sound(
                b"voice",
                &[(b"START", start), (b"END", 100), (b"LOOP", 0), (b"PLAY", 1)],
            );
            fixture.query(b"voice", b"START");
            let mut host = Recording::default();
            assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
            assert_eq!(
                host.lines,
                lines(&[if version <= 290 { start } else { 0 }]),
                "{version}/{start}"
            );
            assert_eq!(host.prepared, 1);
        }
    }
}

#[test]
fn virtual_pcm_padding_keeps_negative_loop_controls_silent_after_the_first_pass() {
    for version in [481, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(b"voice", &[(b"LOOP", 1_i64 << 31), (b"PLAY", 1)]);
        fixture.wait(520);
        for field in [
            b"PLAY".as_slice(),
            b"LOOPCOUNT",
            b"TIME",
            b"DATALEFT",
            b"DATARIGHT",
        ] {
            fixture.query(b"voice", field);
        }
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, lines(&[1, 1, 20, 0, 0]), "{version}");
    }
}

#[test]
fn virtual_pcm_padding_honors_zero_end_and_the_vorbis_short_read_threshold() {
    for version in [481, 555] {
        // With END 0 the prefill reads nothing, and the natural end of the
        // pass that PLAY waits for ends the sound, which leaves no buffer.
        // Vorbis treats the 28 bytes before END 7 as the end and pads zero.
        for (file, end, expected) in [
            (b"tone".as_slice(), 0, [-1, -1, 0]),
            (b"vorbis", 7, [0, 0, 1]),
        ] {
            let mut fixture = Fixture::new(version);
            fixture.file(b"voice", file);
            fixture.sound(b"voice", &[(b"LOOP", 1), (b"END", end), (b"PLAY", 1)]);
            fixture.query(b"voice", b"DATALEFT");
            fixture.query(b"voice", b"DATARIGHT");
            fixture.query(b"voice", b"PLAY");
            let mut host = Recording::default();
            assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
            assert_eq!(host.lines, lines(&expected), "{version}/{file:?}");
        }
    }
}

#[test]
fn logical_sound_loops_keep_fractional_physical_frames_in_the_virtual_ring() {
    for version in [481, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone44k");
        fixture.sound(
            b"voice",
            &[(b"PITCH", 257), (b"END", 17), (b"LOOP", 0), (b"PLAY", 1)],
        );
        fixture.wait(1000);
        fixture.query(b"voice", b"DATALEFT");
        fixture.query(b"voice", b"DATARIGHT");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        // Frequency = 44100 + trunc(22050/256) = 44186 Hz. END 17 ms
        // aligns to 749 PCM frames. After one second, 44186 % 749 = 744;
        // frames 744/745 give 8949/8962, including the native right +4.
        // Dropping the .72 frame on every 20 ms loop gives 44150 frames,
        // phases 708/709 and the incorrect amplitudes 8481/8494.
        assert_eq!(host.lines, lines(&[8949, 8962]), "{version}");
        assert_eq!(host.prepared, 1);
    }
}

#[test]
fn sound_device_and_namespace_reject_ordinary_let_even_with_backing_storage() {
    for (version, directory) in [(247, 64), (290, 66), (481, 129), (500, 77), (555, 129)] {
        let mut device = Fixture::new(version);
        device.command(
            6,
            &[(b"SET", reference(b'@', 4), 1), (b"VALUE", number(0), 1)],
        );
        assert!(
            matches!(
                device.run(&mut Recording::default()).unwrap_err().fault,
                crate::vm::Fault::Invalid("read-only sound device")
            ),
            "{version}"
        );
        let mut namespace = Fixture::new(version);
        namespace.command(
            6,
            &[
                (b"SET", reference(b'$', directory), 3),
                (b"VALUE", string(b"changed"), 3),
            ],
        );
        assert!(
            matches!(
                namespace.run(&mut Recording::default()).unwrap_err().fault,
                crate::vm::Fault::Invalid("read-only sound directory")
            ),
            "{version}"
        );
    }
}

#[test]
fn group_defaults_state_zero_ignores_and_existing_group_file_are_separate_rules() {
    for version in [290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.sound(
            b"group/",
            &[
                (b"E", 0),
                (b"START", 17),
                (b"RESTART", 73),
                (b"END", 341),
                (b"LOOP", 3),
                (b"VOLUME", 173),
                (b"PAN", 73),
                (b"PITCH", 389),
                (b"PLAY", 1),
            ],
        );
        for field in [
            b"EXIST".as_slice(),
            b"E",
            b"START",
            b"RESTART",
            b"END",
            b"LOOP",
            b"VOLUME",
            b"PAN",
            b"PITCH",
            b"PLAY",
        ] {
            fixture.query(b"group/", field);
        }
        fixture.file(b"group/", b"tone");
        fixture.sound(b"group/", &[(b"END", 903), (b"PAUSE", 0)]);
        for field in [
            b"EXIST".as_slice(),
            b"E",
            b"END",
            b"VOLUME",
            b"PAN",
            b"PITCH",
            b"PLAY",
        ] {
            fixture.query(b"group/", field);
        }
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(
            host.lines,
            lines(&[
                0, 0, 0, 0, 0, 3, 256, 256, 0, 0, 1, 0, 500, 256, 256, 256, 0
            ]),
            "{version}"
        );
        let mut invalid = Fixture::new(version);
        invalid.file(b"new/", b"tone");
        assert!(matches!(
            invalid.run(&mut Recording::default()).unwrap_err().fault,
            crate::vm::Fault::Invalid("sound group FILE")
        ));
    }
    let mut old = Fixture::new(247);
    old.sound(b"group/", &[]);
    assert!(matches!(
        old.run(&mut Recording::default()).unwrap_err().fault,
        crate::vm::Fault::Invalid("sound group request")
    ));
    let mut disabled = Fixture::new(247);
    disabled.sound(b"group/", &[]);
    assert_eq!(
        disabled
            .run(&mut Recording {
                disabled: true,
                ..Recording::default()
            })
            .unwrap(),
        Stop::End
    );
}

#[test]
fn low32_negative_fade_is_reachable_and_standalone_fade_does_not_start_playback() {
    for version in [247, 290, 481, 500, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(b"voice", &[(b"FADE", 11)]);
        fixture.file(b"other", b"tone");
        fixture.query(b"voice", b"PLAY");
        fixture.sound(b"voice", &[(b"FADE", 1_i64 << 31), (b"PLAY", 1)]);
        fixture.wait(1000);
        fixture.query(b"voice", b"PLAY");
        fixture.query(b"voice", b"VOLUME");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(host.lines, lines(&[0, 1, 0]), "{version}");
    }
}

#[test]
fn finite_sound_polling_is_repeatable_without_changing_game_time_or_idle_limits() {
    for version in [247, 290, 481, 500, 555] {
        let mut observations = Vec::new();
        for _ in 0..2 {
            let mut fixture = Fixture::new(version);
            fixture.file(b"voice", b"tone");
            fixture.sound(b"voice", &[(b"END", 1), (b"LOOP", 1), (b"PLAY", 1)]);
            fixture.poll_until_stopped();
            fixture.query(b"voice", b"PLAY");
            fixture.query(b"voice", b"TIME");
            fixture.command(
                4,
                &[(b"", b"V\x03\0@\x01\0B\x01\0\x01)\x01\0\0".to_vec(), 1)],
            );
            let mut host = Recording::default();
            let limits = Limits {
                idle_instructions: NonZeroUsize::new(50_000).unwrap(),
                ..Limits::default()
            };
            assert_eq!(
                fixture.run_with_limits(&mut host, limits).unwrap(),
                Stop::End
            );
            assert_eq!(host.lines, lines(&[0, 0, 0]), "{version}");
            assert!((20_000..30_000).contains(&host.instructions));
            observations.push(host.instructions);
        }
        assert_eq!(observations[0], observations[1], "{version}");
        for loops in [0, 1] {
            let mut fixture = Fixture::new(version);
            fixture.file(b"voice", b"tone");
            fixture.sound(b"voice", &[(b"END", 1), (b"LOOP", loops), (b"PLAY", 1)]);
            fixture.poll_until_stopped();
            let limit = if loops == 0 { 50_000 } else { 1000 };
            let limits = Limits {
                idle_instructions: NonZeroUsize::new(limit).unwrap(),
                ..Limits::default()
            };
            assert!(matches!(
                fixture
                    .run_with_limits(&mut Recording::default(), limits)
                    .unwrap_err()
                    .fault,
                crate::vm::Fault::StepLimit(_, _)
            ));
        }
    }
}

#[test]
fn a_busy_wait_reaches_the_end_of_a_long_sound() {
    for version in [247, 555] {
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone44k");
        // Four seconds, with only a query and a branch per pass.
        fixture.sound(b"voice", &[(b"LOOP", 4), (b"PLAY", 1)]);
        fixture.poll_until_stopped();
        fixture.query(b"voice", b"PLAY");
        let mut host = Recording::default();
        let limits = Limits {
            idle_instructions: NonZeroUsize::new(2_000_000).unwrap(),
            ..Limits::default()
        };
        assert_eq!(
            fixture.run_with_limits(&mut host, limits).unwrap(),
            Stop::End
        );
        assert_eq!(host.lines, lines(&[0]), "{version}");
    }
}

#[test]
fn a_busy_wait_moves_only_the_audio_clock_of_an_interval() {
    #[derive(Default)]
    struct Intervals(Vec<(i64, i64)>);
    impl Host for Intervals {
        fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
            Ok(())
        }
        fn effect(&mut self, _: &Command<'_>, _: &Script, _: &[crate::ybn::Argument]) -> Effect {
            Effect::Ignore
        }
        fn sound_output_enabled(&self) -> bool {
            true
        }
        fn sound_output(&mut self, event: SoundOutput<'_>) -> io::Result<()> {
            if let SoundOutput::Interval { audio_ms, game_ms } = event {
                self.0.push((audio_ms, game_ms));
            }
            Ok(())
        }
    }
    Fixture::new(555).with_program(|program| {
        let mut state = state_for_sound(program, 555);
        let mut host = Intervals::default();
        super::advance(&mut state, &mut host).unwrap();
        super::work(&mut state);
        super::work(&mut state);
        super::advance(&mut state, &mut host).unwrap();
        super::advance(&mut state, &mut host).unwrap();
        state.clock_ms += 30;
        super::advance(&mut state, &mut host).unwrap();
        assert_eq!(host.0, [(0, 0), (2, 0), (32, 30)]);
    });
}

#[test]
fn a_moving_clock_ends_a_busy_wait() {
    Fixture::new(555).with_program(|program| {
        let mut state = state_for_sound(program, 555);
        let mut host = Recording::default();
        let mut work = |state: &mut State<'_>, count| {
            let before = state.sound.virtual_ms;
            for _ in 0..count {
                super::work(state);
                super::advance(state, &mut host).unwrap();
            }
            state.sound.virtual_ms - before
        };
        // One millisecond at first, and faster while nothing else moves.
        assert_eq!(work(&mut state, 500), 500);
        assert_eq!(work(&mut state, 500), 1000);
        assert_eq!(work(&mut state, 1), 3);
        state.clock_ms += 1;
        assert_eq!(work(&mut state, 1), 1);
        assert_eq!(work(&mut state, 499), 499);
        assert_eq!(work(&mut state, 1), 1);
        assert_eq!(work(&mut state, 1), 2);
    });
}

#[test]
fn queued_volume_precedes_fade_and_queued_end_precedes_position_on_the_worker() {
    for version in [247, 290, 481, 500, 555] {
        let delay = if version <= 290 { 20 } else { 3 };
        let mut fixture = Fixture::new(version);
        fixture.file(b"voice", b"tone");
        fixture.sound(
            b"voice",
            &[(b"PLAY", 1), (b"FADE", 200), (b"VOLUME", 173), (b"LOOP", 1)],
        );
        fixture.wait(40);
        fixture.sound(b"voice", &[(b"VOLUME", 73)]);
        fixture.wait(delay);
        fixture.query(b"voice", b"VOLUME");
        fixture.sound(b"voice", &[(b"END", 10)]);
        fixture.wait(delay);
        fixture.query(b"voice", b"PLAY");
        fixture.query(b"voice", b"TIME");
        let mut host = Recording::default();
        assert_eq!(fixture.run(&mut host).unwrap(), Stop::End);
        assert_eq!(
            host.lines,
            lines(&[if version <= 290 { 51 } else { 37 }, 0, 0]),
            "{version}"
        );
    }
}
