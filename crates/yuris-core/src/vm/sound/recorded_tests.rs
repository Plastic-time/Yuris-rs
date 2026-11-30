//! Command sequences with the fields that the original handlers and worker
//! had after each of them.

use super::*;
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
        let mut words = line.split(' ');
        let kind = words.next().unwrap();
        let mut id = None;
        if kind == "t" {
            now += words.next().unwrap().parse::<i64>().unwrap();
            runtime.advance(now, &mut Files).unwrap();
        } else {
            let mut command = Decoded {
                id: None,
                file: None,
                numbers: Vec::new(),
                output: None,
            };
            for word in words {
                let (field, value) = word.split_once('=').unwrap();
                match field {
                    "ID" => command.id = Some(Bytes::Borrowed(value.as_bytes())),
                    "FILE" => command.file = Some(Bytes::Borrowed(value.as_bytes())),
                    _ => command
                        .numbers
                        .push((field.as_bytes(), value.parse().unwrap())),
                }
            }
            let name = command.name(version).unwrap();
            if kind == "s" {
                runtime.command(&name, &command, &mut Files).unwrap();
            } else {
                runtime.remove(&name, &mut Files).unwrap();
            }
            id = Some(name);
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
