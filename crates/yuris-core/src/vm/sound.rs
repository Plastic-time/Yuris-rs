use super::{Bytes, Fault, Host, Operands, Place, Program, State, Value, destination_bytes, value};

mod driver;
mod names;
mod spans;
mod state;

pub use driver::{SoundDriver, SoundReply, SoundRequest, SoundRuntime, SoundValue};

pub use state::output::{SoundBuffer, SoundCursor, SoundOutput};

/// Completion of a PLAY that interrupts an unfinished fade-out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SoundPlayRetry {
    Acknowledge,
    Retry,
}

pub(super) struct Sound {
    version: u32,
    runtime: state::Runtime,
    virtual_ms: i64,
    last_game_ms: i64,
    // Calls of `work` since the game's clock moved.
    spins: i64,
    live_origin_set: bool,
    last_output_interval: Option<(i64, i64)>,
}

impl Sound {
    pub(super) fn new(
        version: u32,
        enabled: bool,
        play_retry: Option<SoundPlayRetry>,
    ) -> Result<Self, Fault> {
        let mut runtime = state::Runtime::new(version, enabled)?;
        if let Some(play_retry) = play_retry {
            runtime.set_play_retry(play_retry);
        }
        Ok(Self {
            version,
            runtime,
            virtual_ms: 0,
            last_game_ms: 0,
            spins: 0,
            live_origin_set: false,
            last_output_interval: None,
        })
    }

    pub(super) fn enabled(&self) -> bool {
        self.runtime.enabled
    }
    pub(super) fn directory(&self) -> &'static [u8] {
        names::directory(self.version)
    }
    pub(super) fn directory_slot(&self) -> u16 {
        names::directory_slot(self.version)
    }
}

struct Decoded<'a> {
    id: Option<Bytes<'a>>,
    file: Option<Bytes<'a>>,
    numbers: Vec<(&'a [u8], i64)>,
    output: Option<(Place, u8)>,
}

impl Decoded<'_> {
    fn int(&self, name: &[u8]) -> Option<i64> {
        self.numbers
            .iter()
            .rev()
            .find(|(field, _)| *field == name)
            .map(|(_, value)| *value)
    }

    /// None for a missing modern ID. 481, 500 and 555 pass a null pointer
    /// to the name normalizer, which crashes the engine (Erewhon 0x414424,
    /// euphoria 1.02 0x407fa8, Drapri 0x457024).
    fn name(&self, version: u32) -> Result<Option<Vec<u8>>, Fault> {
        let id = match &self.id {
            Some(id) => id.get(),
            None if version <= 290 => b"",
            None => return Ok(None),
        };
        names::normalize(version, id, self.int(b"NO")).map(Some)
    }
}

fn decode<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
    version: u32,
) -> Result<Decoded<'a>, Fault> {
    let mut result = Decoded {
        id: None,
        file: None,
        numbers: Vec::new(),
        output: None,
    };
    result
        .numbers
        .try_reserve_exact(input.args.len())
        .map_err(Fault::Allocation)?;
    for argument in input.args {
        let definition = input
            .command
            .arguments
            .get(usize::from(argument.id))
            .ok_or(Fault::Invalid("sound argument index"))?;
        let bytes = destination_bytes(input.script, argument)?;
        if definition.name == b"LET" {
            result.output = Some((
                value::evaluate(state.precision, state.rules, bytes, |place| {
                    program.read(state, input.id, place)
                })?
                .place()?,
                argument.value_type,
            ));
            continue;
        }
        let evaluated = program.evaluate(state, input.id, argument.value_type, bytes)?;
        match definition.name {
            b"ID" => result.id = Some(evaluated.string()?),
            b"FILE" if input.command.name == b"SOUND" => result.file = Some(evaluated.string()?),
            name => {
                let number = evaluated.fistp_int()?;
                numeric_range(version, definition.flags, number)?;
                result.numbers.push((name, number));
            }
        }
    }
    Ok(result)
}

pub(super) fn advance(state: &mut State<'_>, host: &mut impl Host) -> Result<(), Fault> {
    if host.sound_driver().is_some() {
        state.sound.runtime.enabled = host.sound_enabled();
        return Ok(());
    }
    let now = if let Some(live) = &state.live {
        if !state.sound.live_origin_set {
            state.sound.runtime.clock_origin(live.time.system_ms);
            state.sound.live_origin_set = true;
        }
        live.time.system_ms
    } else {
        let sound = &mut state.sound;
        let elapsed = state.clock_ms.saturating_sub(sound.last_game_ms).max(0);
        sound.virtual_ms = sound.virtual_ms.saturating_add(elapsed);
        if elapsed != 0 {
            sound.spins = 0;
        }
        sound.last_game_ms = state.clock_ms;
        sound.virtual_ms
    };
    if host.sound_output_enabled()
        && state.sound.last_output_interval != Some((now, state.clock_ms))
    {
        state::output::emit(
            host,
            SoundOutput::Interval {
                audio_ms: now,
                game_ms: state.clock_ms,
            },
        )?;
        state.sound.last_output_interval = Some((now, state.clock_ms));
    }
    state.sound.runtime.advance(now, host)
}

pub(super) fn work(state: &mut State<'_>) {
    if state.live.is_none()
        && state.clock_ms == state.sound.last_game_ms
        && state.sound.runtime.has_work()
    {
        // A loop that only polls a sound must see its end before the
        // instruction budget ends the run.
        let elapsed = 1 + state.sound.spins / 500;
        state.sound.spins += 1;
        state.sound.virtual_ms = state.sound.virtual_ms.saturating_add(elapsed);
    }
}

pub(super) fn execute<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<(), Fault> {
    let version = state.sound.version;
    let decoded = decode(program, state, input, version)?;
    if input.command.name == b"SOUND" && !state.sound.enabled() {
        return Ok(());
    }
    // The VM skips a command whose missing ID crashes the engine.
    let Some(name) = decoded.name(version)? else {
        return Ok(());
    };
    if let Some(driver) = host.sound_driver() {
        let request = match input.command.name {
            b"SOUND" => SoundRequest::Set {
                id: name,
                file: decoded.file.as_ref().map(|file| file.get().to_vec()),
                numbers: decoded
                    .numbers
                    .iter()
                    .map(|(key, value)| (key.to_vec(), *value))
                    .collect(),
            },
            b"SOUNDEND" => SoundRequest::Remove(name),
            b"SOUNDINFO" => SoundRequest::Query {
                id: name,
                fields: query_fields(&decoded, version)
                    .map(<[u8]>::to_vec)
                    .collect(),
            },
            _ => return Err(Fault::Unsupported("sound command")),
        };
        let requests = match request {
            SoundRequest::Query { id, fields } if fields.len() > 1 => fields
                .into_iter()
                .map(|field| SoundRequest::Query {
                    id: id.clone(),
                    fields: vec![field],
                })
                .collect(),
            request => vec![request],
        };
        for request in requests {
            let reply = driver.request(request)?;
            let missing = reply.iter().any(Option::is_none);
            for value in reply {
                let value = value
                    .map(|value| match value {
                        SoundValue::Integer(value) => Ok(Value::Integer(value)),
                        SoundValue::File(bytes) => Bytes::owned(bytes).map(Value::String),
                    })
                    .transpose()?;
                write_result(program, state, input.id, decoded.output.as_ref(), value)?;
            }
            if missing {
                break;
            }
        }
        return Ok(());
    }
    match input.command.name {
        b"SOUND" => state.sound.runtime.command(&name, &decoded, host),
        b"SOUNDEND" => state.sound.runtime.remove(&name, host),
        b"SOUNDINFO" => {
            let output = decoded.output.as_ref();
            if state.sound.runtime.exists(&name) {
                for field in query_fields(&decoded, version) {
                    let value = if field == b"FILE" {
                        Value::String(super::native::copy(
                            state.sound.runtime.filename(&name).unwrap_or_default(),
                        )?)
                    } else {
                        Value::Integer(state.sound.runtime.query(&name, field, host)?)
                    };
                    write_result(program, state, input.id, output, Some(value))?;
                }
            } else {
                write_result(program, state, input.id, output, None)?;
            }
            Ok(())
        }
        _ => Err(Fault::Unsupported("sound command")),
    }
}

fn query_fields<'a>(
    decoded: &'a Decoded<'_>,
    version: u32,
) -> impl Iterator<Item = &'static [u8]> + 'a {
    let short = [
        b"EXIST".as_slice(),
        b"E",
        b"PLAY",
        b"PAUSE",
        b"VOLUME",
        b"PAN",
        b"PITCH",
    ]
    .into_iter()
    .find(|field| !(*field == b"PAUSE" && version == 247) && decoded.int(field).is_some());
    short.into_iter().chain(
        [
            b"FILETYPE".as_slice(),
            b"FILE",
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
        ]
        .into_iter()
        .filter(move |field| short.is_none() && decoded.int(field).is_some()),
    )
}

fn write_result<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    script: u32,
    output: Option<&(Place, u8)>,
    value: Option<Value<'a>>,
) -> Result<(), Fault> {
    if let Some((place, kind)) = output {
        let value = value.unwrap_or(if *kind == 3 {
            Value::EMPTY
        } else {
            Value::Integer(0)
        });
        return write(program, state, script, place, *kind, value);
    }
    // Missing LET selects metadata[0], flat cell 0, not the @0 getter.
    let variable = match program.variable_mut(state, script, 0) {
        Ok(variable) => variable,
        Err(Fault::Variable(0)) => return Ok(()),
        Err(error) => return Err(error),
    };
    if variable.flat_len() == 0 {
        return Ok(());
    }
    let value = value.unwrap_or_else(|| {
        if matches!(variable.flat_value(0), Value::String(_)) {
            Value::EMPTY
        } else {
            Value::Integer(0)
        }
    });
    let value = match (variable.flat_value(0), value) {
        (Value::Integer(_), value @ Value::Integer(_))
        | (Value::String(_), value @ Value::String(_)) => value,
        (Value::Float(_), Value::Integer(value)) => Value::Float(value as f64),
        _ => return Err(Fault::Invalid("sound result type")),
    };
    variable.write_flat(0, value)
}

fn write<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    script: u32,
    place: &Place,
    kind: u8,
    value: Value<'a>,
) -> Result<(), Fault> {
    // Native result setters reject flat bounds before testing the type.
    // A bad axis whose flat index is valid keeps the VM's strict-axis fault.
    if super::register(state.layout, place).is_none()
        && let super::Selection::Cell(indices) = &place.selection
    {
        match program.variable_mut(state, script, place.slot) {
            Ok(variable) => {
                if indices.len() == variable.sizes().len() {
                    let flat = indices.iter().zip(variable.sizes()).try_fold(
                        0_i128,
                        |flat, (&index, &length)| {
                            flat.checked_mul(i128::from(length))?
                                .checked_add(i128::from(index))
                        },
                    );
                    if flat.is_some_and(|flat| flat < 0 || flat >= variable.flat_len() as i128) {
                        return Ok(());
                    }
                }
            }
            Err(Fault::Variable(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let value = match (kind, value) {
        (3, value @ Value::String(_)) => value,
        (3, _) | (_, Value::String(_)) => return Err(Fault::Invalid("sound result type")),
        (2, Value::Integer(value)) => Value::Float(value as f64),
        (_, value) => value,
    };
    program.store(state, script, place, value)
}

/// Native source metadata, independent of the host's PCM representation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundFile {
    pub name: Vec<u8>,
    /// 1 is Ogg Vorbis; 2 is WAV.
    pub file_type: i8,
    /// 0 is PCM, 1 is Vorbis, 2 is ACM-converted WAV.
    pub codec: i8,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub sample_rate: u32,
    pub frames: u64,
    pub total_ms: i64,
}

/// A found resource that cannot be used differs from a missing filename.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundAsset {
    Missing,
    Loaded(SoundFile),
    /// Type 0 is an unsupported resource kind and always fails. Types 1/2
    /// indicate a known codec's metadata load failed. In 555, execution
    /// continues with an occupied source until the node is removed.
    Invalid {
        name: Vec<u8>,
        file_type: i8,
    },
}

/// The logical counter and physical source can differ across a loop or padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundPosition {
    /// Signed PCM byte count used by TIME, sampled only by the sound worker.
    pub time_bytes: i64,
    /// Source at this instant, before gain or pan, used only by DATA queries.
    pub sample: SoundSamplePosition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundSamplePosition {
    /// Byte offset in the decoded source, with playback boundaries resolved.
    SourceByte(u64),
    Silence,
    Unavailable,
}

/// Command argument flags select different native tables in each layout.
pub(super) fn numeric_range(version: u32, flag: u8, value: i64) -> Result<(), Fault> {
    let (volume, spatial) = match version {
        247 => (9, 11),
        290 | 500 => (11, 13),
        481 | 555 => (12, 14),
        _ => return Err(Fault::Unsupported("sound version")),
    };
    let valid = match flag {
        0 => true,
        1 => value >= 0,
        2 => value >= 1,
        3 => value as u32 <= 1,
        flag if flag == volume => value as u32 <= 256,
        flag if flag == spatial => value as u32 <= 512,
        _ => return Err(Fault::Unsupported("sound argument flag")),
    };
    if valid {
        Ok(())
    } else {
        Err(Fault::Invalid("sound operand range"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::{Effect, Host, Limits, Site, Stop};
    use crate::ybn::{Command, CommandArgument, Commands, Label, Labels, Script, Variables};
    use std::collections::HashMap;
    use std::io;

    fn guard_program(
        version: u32,
        flag: u8,
        values: &[i64],
    ) -> (Result<Stop, super::super::Error>, usize) {
        let operands = values.iter().map(|value| {
            let mut bytes = b"L\x08\0".to_vec();
            bytes.extend(value.to_le_bytes());
            (1, bytes)
        });
        guard_operands(version, flag, &operands.collect::<Vec<_>>())
    }

    fn guard_operands(
        version: u32,
        flag: u8,
        operands: &[(u8, Vec<u8>)],
    ) -> (Result<Stop, super::super::Error>, usize) {
        let commands = Commands {
            reserved: 0,
            commands: vec![
                Command {
                    name: b"SOUND",
                    arguments: vec![
                        CommandArgument {
                            name: b"ID",
                            type_code: 1,
                            flags: 0,
                        },
                        CommandArgument {
                            name: b"VOLUME",
                            type_code: 0,
                            flags: flag,
                        },
                    ],
                },
                Command {
                    name: b"END",
                    arguments: vec![],
                },
            ],
            trailing: &[],
        };
        let mut data = b"M\x06\0\"leaf\"".to_vec();
        let mut descriptors = vec![(0u16, 3u8, 0u8, data.len() as u32, 0u32)];
        for (kind, operand) in operands {
            let offset = data.len() as u32;
            data.extend(operand);
            // Native SOUND ignores this compound-assignment tag.
            descriptors.push((1, *kind, 7, operand.len() as u32, offset));
        }
        let count = descriptors.len() as u8;
        let mut argument_bytes = Vec::new();
        for (id, kind, assignment, size, offset) in descriptors {
            argument_bytes.extend(id.to_le_bytes());
            argument_bytes.extend([kind, assignment]);
            argument_bytes.extend(size.to_le_bytes());
            argument_bytes.extend(offset.to_le_bytes());
        }
        let mut bytes = b"YSTB".to_vec();
        bytes.extend(version.to_le_bytes());
        if version <= 290 {
            let length = 12 + argument_bytes.len() as u32;
            for word in [length, data.len() as u32, 32 + length, 0, 0, 0] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend([0, count, 1, 0, 0, 0]);
            bytes.extend(argument_bytes);
            bytes.extend([1, 0, 2, 0, 0, 0]);
            bytes.extend(data);
        } else {
            for word in [2, 8, argument_bytes.len() as u32, data.len() as u32, 8, 0] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend([0, count, 0, 0, 1, 0, 0, 0]);
            bytes.extend(argument_bytes);
            bytes.extend(data);
            bytes.extend([1u32, 2].into_iter().flat_map(u32::to_le_bytes));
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
        let variables = Variables { variables: vec![] };
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        };
        #[derive(Default)]
        struct Effects(usize);
        impl Host for Effects {
            fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
                Ok(())
            }
            fn effect(
                &mut self,
                _: &Command<'_>,
                _: &Script,
                _: &[crate::ybn::Argument],
            ) -> Effect {
                self.0 += 1;
                Effect::Ignore
            }
        }
        let mut host = Effects::default();
        let result = program.run(&mut host, Limits::default());
        (result, host.0)
    }

    #[test]
    fn sound_validation_precedes_host_effects_and_checks_overwritten_operands() {
        for (version, flag) in [(247, 9), (290, 11), (481, 12), (500, 11), (555, 12)] {
            for values in [&[73][..], &[(1_i64 << 32) + 73]] {
                assert_eq!(guard_program(version, flag, values).0.unwrap(), Stop::End);
            }
            for values in [&[257][..], &[(1_i64 << 32) + 257], &[257, 73]] {
                let (result, effects) = guard_program(version, flag, values);
                assert!(matches!(
                    result.unwrap_err().fault,
                    Fault::Invalid("sound operand range")
                ));
                assert_eq!(effects, 0);
            }
        }
    }

    #[test]
    fn sound_float_operands_use_native_truncation_and_integer_indefinite() {
        for (value, expected) in [
            (17.875, 17),
            (-19.375, -19),
            (f64::NAN, i64::MIN),
            (f64::INFINITY, i64::MIN),
            (f64::NEG_INFINITY, i64::MIN),
            (9_223_372_036_854_775_808.0, i64::MIN),
            (-9_223_372_036_854_775_808.0, i64::MIN),
        ] {
            assert_eq!(Value::Float(value).fistp_int().unwrap(), expected);
        }
        assert_eq!(
            Value::Integer(0x1_0000_0017).fistp_int().unwrap(),
            0x1_0000_0017
        );
        assert!(Value::EMPTY.fistp_int().is_err());
    }

    #[test]
    fn sound_commands_convert_float_operands_with_fistp() {
        // FISTP stores 2^63 as the integer indefinite. Its low DWORD, 0,
        // passes the VOLUME guard; a saturating conversion would not.
        let mut operand = b"F\x08\0".to_vec();
        operand.extend(2f64.powi(63).to_le_bytes());
        for (version, flag) in [(247, 9), (290, 11), (481, 12), (500, 11), (555, 12)] {
            let (result, _) = guard_operands(version, flag, &[(2, operand.clone())]);
            assert_eq!(result.unwrap(), Stop::End, "{version}");
        }
    }

    #[test]
    fn sound_operand_ranges_use_each_versions_flag_table() {
        for (version, volume, spatial) in [
            (247, 9, 11),
            (290, 11, 13),
            (481, 12, 14),
            (500, 11, 13),
            (555, 12, 14),
        ] {
            for (flag, maximum) in [(3, 1), (volume, 256), (spatial, 512)] {
                for value in [0, 1, maximum, (1_i64 << 32) + maximum, i64::MIN] {
                    assert!(
                        numeric_range(version, flag, value).is_ok(),
                        "{version}/{flag}/{value}"
                    );
                }
                for value in [-1, maximum + 1, (1_i64 << 32) + maximum + 1] {
                    assert!(
                        numeric_range(version, flag, value).is_err(),
                        "{version}/{flag}/{value}"
                    );
                }
            }
            for value in [0, 17, i64::MAX] {
                assert!(numeric_range(version, 1, value).is_ok());
            }
            for value in [-1, i64::MIN] {
                assert!(numeric_range(version, 1, value).is_err());
            }
            for value in [1, 17, i64::MAX] {
                assert!(numeric_range(version, 2, value).is_ok());
            }
            for value in [0, -1, i64::MIN] {
                assert!(numeric_range(version, 2, value).is_err());
            }
            for value in [i64::MIN, -19, 0, i64::MAX] {
                assert!(numeric_range(version, 0, value).is_ok());
            }
        }
    }
}

#[cfg(test)]
#[path = "sound/regression.rs"]
mod regression;

#[cfg(test)]
#[path = "sound/playback_tests.rs"]
mod playback_tests;
