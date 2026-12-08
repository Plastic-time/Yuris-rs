//! Command sequences with the fields that the original handlers and worker
//! had after each of them.

use super::*;
use crate::vm::sound::state::output::{SoundBuffer, SoundCursor, SoundOutput};
use crate::vm::{Bytes, Effect, Site};
use crate::ybn::{Argument, Command, Script};
use std::collections::BTreeMap;
use std::io;

struct Files;

impl Host for Files {
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    fn effect(&mut self, _: &Command<'_>, _: &Script, _: &[Argument]) -> Effect {
        Effect::Ignore
    }
    fn sound_asset(&mut self, name: &[u8]) -> io::Result<SoundAsset> {
        let (sample_rate, channels, bits_per_sample, frames) = match name {
            b"a" => (8000, 1, 8, 12000),
            b"b" => (22050, 2, 16, 30001),
            b"c" => (11025, 1, 16, 5000),
            b"d" => (8000, 1, 8, 700),
            b"six-channels" => (44100, 6, 16, 5000),
            b"odd-width" => (44100, 1, 12, 5000),
            b"slow" => (99, 1, 16, 99),
            b"fast" => (200_001, 1, 16, 5000),
            b"slowest" => (100, 1, 8, 250),
            b"fastest" => (200_000, 2, 32, 5000),
            b"packed" => (44100, 2, 24, 5000),
            _ => return Ok(SoundAsset::Missing),
        };
        Ok(SoundAsset::Loaded(SoundFile {
            name: name.to_vec(),
            file_type: 2,
            codec: 0,
            channels,
            bits_per_sample,
            sample_rate,
            frames,
            total_ms: (frames * 1000 / u64::from(sample_rate)) as i64,
        }))
    }
}

const FIELDS: [&str; 15] = [
    "EXIST",
    "E",
    "PLAY",
    "PAUSE",
    "VOLUME",
    "PAN",
    "PITCH",
    "START",
    "RESTART",
    "END",
    "LOOP",
    "LOOPCOUNT",
    "TIME",
    "TOTALTIME",
    "RING",
];

/// A byte of every source's data.
fn byte(index: i64) -> u8 {
    let hash = u64::from((index as u32).wrapping_mul(2654435761));
    let hash = (hash.wrapping_mul(hash) >> 17) as u32;
    (u64::from(hash).wrapping_mul(2654435761) >> 19) as u8
}

/// An Adler-32 sum over some bytes of the buffer.
fn ring(version: u32, node: &Node) -> i64 {
    if !node.buffer {
        return 0;
    }
    let (mut low, mut high) = (1, 0);
    for position in (0..node.ring_bytes(version)).step_by(97) {
        let source = node.pcm.source_at(position).flatten();
        low = (low + i64::from(source.map_or(0, byte))) % 65521;
        high = (high + low) % 65521;
    }
    high << 16 | low
}

fn parse(words: &str) -> Decoded<'_> {
    let mut command = Decoded {
        id: None,
        file: None,
        numbers: Vec::new(),
        output: None,
    };
    for word in words.split(' ') {
        let (field, value) = word.split_once('=').unwrap();
        match field {
            "ID" => command.id = Some(Bytes::Borrowed(value.as_bytes())),
            "FILE" => command.file = Some(Bytes::Borrowed(value.as_bytes())),
            _ => command
                .numbers
                .push((field.as_bytes(), value.parse().unwrap())),
        }
    }
    command
}

/// A command after "! " made the original's worker return a fatal code and
/// exit, and the recording stops there. Headless playback goes on, so the
/// command still has to succeed. A handler that returns a negative code is
/// not recorded at all.
fn fatal(line: &str) -> (bool, &str) {
    line.strip_prefix("! ")
        .map_or((false, line), |command| (true, command))
}

/// Run one sequence. Commands start with "s" for SOUND, "e" for SOUNDEND or
/// "t" for elapsed milliseconds. A line that starts with "=" has the fields of
/// an object that changed, which are zero at first.
fn run(version: u32, lines: &[&str]) {
    let mut now = 1000;
    let mut runtime = Runtime::new(version, true).unwrap();
    runtime.clock_origin(now);
    let mut expected = BTreeMap::new();
    let mut lines = lines.iter().peekable();
    while let Some(line) = lines.next() {
        let (fatal, line) = fatal(line);
        let mut words = line.split(' ');
        let kind = words.next().unwrap();
        let mut id = None;
        if kind == "t" {
            now += words.next().unwrap().parse::<i64>().unwrap();
            runtime.advance(now, &mut Files).unwrap();
        } else {
            let command = parse(line.split_once(' ').unwrap().1);
            let name = command.name(version).unwrap().unwrap();
            if kind == "s" {
                runtime.command(&name, &command, &mut Files).unwrap();
            } else {
                runtime.remove(&name, &mut Files).unwrap();
            }
            id = Some(name);
        }
        if fatal {
            assert!(lines.next().is_none(), "{line}");
            return;
        }
        while let Some(change) = lines.next_if(|line| line.starts_with("= ")) {
            let mut words = change[2..].split(' ');
            let key = words.next().unwrap();
            let fields = expected.entry(key).or_insert([0; FIELDS.len()]);
            for word in words {
                if word == "gone" {
                    expected.remove(key);
                    break;
                }
                let (field, value) = word.split_once('=').unwrap();
                let index = FIELDS.iter().position(|name| *name == field).unwrap();
                fields[index] = value.parse().unwrap();
            }
        }
        let mut found = false;
        for (key, fields) in &expected {
            let name = names::normalize(version, key.as_bytes(), None).unwrap();
            found |= id.as_ref() == Some(&name);
            assert!(runtime.exists(&name), "{line}: {key}");
            for (field, value) in FIELDS.iter().zip(fields) {
                let actual = if *field == "RING" {
                    ring(version, &runtime.nodes[&name])
                } else {
                    runtime.query(&name, field.as_bytes(), &mut Files).unwrap()
                };
                assert_eq!(actual, *value, "{line}: {key} {field}");
            }
        }
        if let Some(id) = id {
            assert_eq!(runtime.exists(&id), found, "{line}");
        }
    }
}

/// A buffer of the original's `IDirectSoundBuffer` calls.
struct Buffer {
    number: usize,
    ring: Vec<u8>,
    align: i64,
    rate: i64,
    frequency: i64,
    position: i64,
    fraction: i64,
    tick: i64,
    playing: bool,
}

impl Buffer {
    fn advance(&mut self, now: i64) {
        if self.playing {
            let moved = (now - self.tick) * self.frequency + self.fraction;
            self.fraction = moved % 1000;
            self.position = (self.position + moved / 1000 * self.align) % self.ring.len() as i64;
        }
        self.tick = now;
    }
}

/// Writes down each call with the number of the buffer, in creation order.
#[derive(Default)]
struct Calls {
    now: i64,
    created: usize,
    private: Vec<u8>,
    buffers: BTreeMap<Vec<u8>, Buffer>,
    locked: (u64, u64),
    log: Vec<String>,
}

impl Host for Calls {
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    fn effect(&mut self, _: &Command<'_>, _: &Script, _: &[Argument]) -> Effect {
        Effect::Ignore
    }
    fn sound_asset(&mut self, name: &[u8]) -> io::Result<SoundAsset> {
        Files.sound_asset(name)
    }
    fn sound_output_enabled(&self) -> bool {
        true
    }
    fn sound_output_dispose(&mut self, id: &[u8]) -> io::Result<()> {
        self.buffers.remove(id);
        Ok(())
    }
    fn sound_cursor(&mut self, id: &[u8]) -> io::Result<Option<SoundCursor>> {
        Ok(self.buffers.get_mut(id).map(|buffer| {
            buffer.advance(self.now);
            SoundCursor {
                bytes: buffer.position as u64,
                fraction: buffer.fraction as u16,
            }
        }))
    }
    fn sound_output(&mut self, event: SoundOutput<'_>) -> io::Result<()> {
        let (id, operation) = match event {
            SoundOutput::Interval { .. } => return Ok(()),
            SoundOutput::Advance { audio_ms } => {
                self.now = audio_ms;
                return Ok(());
            }
            SoundOutput::Buffer { id, operation } => (id, operation),
        };
        // The silent sound that every engine keeps was not part of the record.
        if id == self.private {
            return Ok(());
        }
        if let SoundBuffer::Create { private_wave, .. } = operation
            && private_wave
        {
            self.private = id.to_vec();
            return Ok(());
        }
        if let SoundBuffer::Create { file, bytes, .. } = operation {
            assert!(!self.buffers.contains_key(id));
            let number = self.created;
            self.created += 1;
            let (rate, channels, bits) = (file.sample_rate, file.channels, file.bits_per_sample);
            self.log
                .push(format!("create {number} {bytes} {rate} {channels} {bits}"));
            let buffer = Buffer {
                number,
                ring: vec![0; bytes as usize],
                align: i64::from(channels * bits / 8),
                rate: rate.into(),
                frequency: rate.into(),
                position: 0,
                fraction: 0,
                tick: self.now,
                playing: false,
            };
            self.buffers.insert(id.to_vec(), buffer);
            return Ok(());
        }
        let buffer = self.buffers.get_mut(id).unwrap();
        buffer.advance(self.now);
        let n = buffer.number;
        let call = match operation {
            SoundBuffer::Create { .. } => unreachable!(),
            SoundBuffer::Volume(value) => format!("vol {n} {value}"),
            SoundBuffer::Pan(value) => format!("pan {n} {value}"),
            SoundBuffer::Frequency(value) => {
                if value == 0 {
                    buffer.frequency = buffer.rate;
                } else if (100..=200_000).contains(&value) {
                    buffer.frequency = value.into();
                }
                format!("freq {n} {value}")
            }
            SoundBuffer::Play {
                reserved,
                priority,
                flags,
            } => {
                buffer.playing = true;
                format!("play {n} {reserved} {priority} {flags}")
            }
            SoundBuffer::Stop => {
                buffer.playing = false;
                format!("stop {n}")
            }
            SoundBuffer::Release => {
                self.buffers.remove(id);
                format!("release {n}")
            }
            SoundBuffer::Lock {
                offset,
                bytes,
                flags,
            } => {
                self.locked = (offset, bytes);
                format!("lock {n} {offset} {bytes} {flags}")
            }
            SoundBuffer::Write {
                offset,
                source,
                bytes,
            } => {
                for index in 0..bytes {
                    buffer.ring[(offset + index) as usize] =
                        source.map_or(0, |source| byte((source + index) as i64));
                }
                return Ok(());
            }
            SoundBuffer::Unlock {
                first_bytes,
                second_bytes,
            } => {
                let (offset, bytes) = self.locked;
                let data = &buffer.ring[offset as usize..(offset + bytes) as usize];
                let (mut low, mut high) = (1, 0);
                for value in data {
                    low = (low + u32::from(*value)) % 65521;
                    high = (high + low) % 65521;
                }
                let sum = high << 16 | low;
                format!("unlock {n} {first_bytes} {second_bytes} {sum:08x}")
            }
            SoundBuffer::GetCurrentPosition { play, write } => {
                format!("pos {n} {} {}", u8::from(play), u8::from(write))
            }
        };
        self.log.push(call);
        Ok(())
    }
}

/// Run one sequence with a line that starts with ">" for the calls that the
/// original made. A final "*n" repeats a call.
fn run_calls(version: u32, lines: &[&str]) {
    let mut now = 1000;
    let mut runtime = Runtime::new(version, true).unwrap();
    runtime.clock_origin(now);
    let mut silent = Runtime::new(version, true).unwrap();
    silent.clock_origin(now);
    let mut host = Calls {
        now,
        ..Calls::default()
    };

    let mut lines = lines.iter().peekable();
    while let Some(line) = lines.next() {
        let (fatal, line) = fatal(line);
        let (kind, rest) = line.split_once(' ').unwrap();
        if kind == "t" {
            now += rest.parse::<i64>().unwrap();
            runtime.advance(now, &mut host).unwrap();
            silent.advance(now, &mut Files).unwrap();
        } else {
            let command = parse(rest);
            let name = command.name(version).unwrap().unwrap();
            if kind == "s" {
                runtime.command(&name, &command, &mut host).unwrap();
                silent.command(&name, &command, &mut Files).unwrap();
            } else {
                runtime.remove(&name, &mut host).unwrap();
                silent.remove(&name, &mut Files).unwrap();
            }
        }
        if fatal {
            assert!(lines.next().is_none(), "{line}");
            return;
        }
        let mut expected = Vec::new();
        if let Some(calls) = lines.next_if(|line| line.starts_with("> ")) {
            for call in calls[2..].split(';') {
                let (call, count) = call.split_once('*').unwrap_or((call, "1"));
                for _ in 0..count.parse().unwrap() {
                    expected.push(call);
                }
            }
        }
        assert_eq!(host.log, expected, "{line}");
        host.log.clear();
        assert_eq!(runtime.order, silent.order, "{line}");
        for (id, node) in &runtime.nodes {
            assert!(*id == host.private || *node == silent.nodes[id], "{line}");
        }
    }
}

/// CreateSoundBuffer of the measured system library takes one or two channels,
/// 8, 16, 24 or 32 bits and 100 to 200000 Hz. The originals end on any failure
/// in FILE, except 555, whose object stays without a buffer.
#[test]
fn a_source_that_directsound_rejects_fails_where_the_originals_fail() {
    for version in [247, 290, 481, 500, 555] {
        for output in [false, true] {
            let run = |words: &str, runtime: &mut Runtime, host: &mut Calls| {
                let command = parse(words);
                let name = command.name(version).unwrap().unwrap();
                if output {
                    runtime.command(&name, &command, host)
                } else {
                    runtime.command(&name, &command, &mut Files)
                }
            };
            for (file, total) in [("slowest", 2500), ("fastest", 25), ("packed", 113)] {
                let mut runtime = Runtime::new(version, true).unwrap();
                let mut host = Calls::default();
                let words = format!("ID=x FILE={file}");
                run(&words, &mut runtime, &mut host).unwrap();
                run("ID=x PLAY=1", &mut runtime, &mut host).unwrap();
                let name = names::normalize(version, b"x", None).unwrap();
                assert_eq!(runtime.nodes[&name].state, 2, "{version} {file}");
                assert_eq!(runtime.nodes[&name].file.total_ms, total);
                assert_eq!(host.log.iter().any(|call| call == "play 0 0 0 1"), output);
            }
            for (file, channels, total) in [
                ("six-channels", 6, 113),
                ("odd-width", 1, 113),
                ("slow", 1, 1000),
                ("fast", 1, 24),
            ] {
                let mut runtime = Runtime::new(version, true).unwrap();
                let mut host = Calls::default();
                let words = format!("ID=x FILE={file} VOLUME=73 END=9");
                let result = run(&words, &mut runtime, &mut host);
                let name = names::normalize(version, b"x", None).unwrap();
                assert!(host.log.is_empty(), "{version} {file}: {:?}", host.log);
                if version != 555 {
                    assert!(
                        matches!(result, Err(Fault::Invalid("sound decoding"))),
                        "{version} {file}"
                    );
                    continue;
                }
                result.unwrap();
                run("ID=x PLAY=1", &mut runtime, &mut host).unwrap();
                run("ID=x FILE=a", &mut runtime, &mut host).unwrap();
                run("ID=x PLAY=1", &mut runtime, &mut host).unwrap();
                assert!(host.log.is_empty(), "{file}: {:?}", host.log);
                let mut query = |field: &[u8]| runtime.query(&name, field, &mut Files).unwrap();
                assert_eq!(query(b"EXIST"), 1);
                assert_eq!(query(b"PLAY"), 0);
                assert_eq!(query(b"VOLUME"), 73);
                assert_eq!(query(b"END"), 0, "FILE clears it and the loader fails");
                assert_eq!(query(b"CHANNEL"), channels);
                assert_eq!(query(b"TOTALTIME"), total);
                runtime.remove(&name, &mut Files).unwrap();
                run("ID=x FILE=d", &mut runtime, &mut host).unwrap();
                assert_eq!(runtime.nodes[&name].state, 1, "{file}");
            }
        }
    }
}

#[test]
fn recorded_sequences_make_the_original_calls() {
    let lines: Vec<_> = include_str!("recorded_calls.txt").lines().collect();
    let mut version = 0;
    for sequence in lines.chunk_by(|_, next| !next.starts_with("v ")) {
        version = sequence[0][2..].parse().unwrap();
        run_calls(version, &sequence[1..]);
    }
    assert_eq!(version, 555);
}

#[test]
fn recorded_sequences_have_the_original_fields() {
    let lines: Vec<_> = include_str!("recorded.txt").lines().collect();
    let mut version = 0;
    for sequence in lines.chunk_by(|_, next| !next.starts_with("v ")) {
        version = sequence[0][2..].parse().unwrap();
        run(version, &sequence[1..]);
    }
    assert_eq!(version, 555);
}
