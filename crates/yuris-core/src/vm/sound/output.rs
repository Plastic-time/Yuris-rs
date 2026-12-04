//! Ordered DirectSound requests. The host owns PCM and the physical cursor.

use super::super::super::{Fault, Host};
use super::super::names;
use super::super::{SoundFile, SoundSamplePosition};
use super::{Node, Runtime, descendant};

/// A physical position within a playback ring, independent of logical TIME.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundCursor {
    pub bytes: u64,
    /// Fraction of a source frame, in thousandths.
    pub fraction: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundOutput<'a> {
    Interval {
        audio_ms: i64,
        game_ms: i64,
    },
    Advance {
        audio_ms: i64,
    },
    Buffer {
        id: &'a [u8],
        operation: SoundBuffer<'a>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundBuffer<'a> {
    Create {
        file: &'a SoundFile,
        bytes: u64,
        private_wave: bool,
    },
    Volume(i32),
    Pan(i32),
    Frequency(u32),
    Play {
        reserved: u32,
        priority: u32,
        flags: u32,
    },
    Stop,
    Release,
    Lock {
        offset: u64,
        bytes: u64,
        flags: u32,
    },
    Write {
        offset: u64,
        source: Option<u64>,
        bytes: u64,
    },
    Unlock {
        first_bytes: u64,
        second_bytes: u64,
    },
    GetCurrentPosition {
        play: bool,
        write: bool,
    },
}

pub(in crate::vm::sound) fn emit(
    host: &mut impl Host,
    event: SoundOutput<'_>,
) -> Result<(), Fault> {
    if host.sound_output_enabled() {
        host.sound_output(event).map_err(Fault::Host)?;
    }
    Ok(())
}

pub(super) fn buffer(
    host: &mut impl Host,
    id: &[u8],
    operation: SoundBuffer<'_>,
) -> Result<(), Fault> {
    emit(host, SoundOutput::Buffer { id, operation })
}

pub(super) fn stop_release(host: &mut impl Host, id: &[u8]) -> Result<(), Fault> {
    buffer(host, id, SoundBuffer::Stop)?;
    buffer(host, id, SoundBuffer::Release)
}

/// The native helpers use log10, an explicit truncating FISTP, then clipping.
pub(super) fn volume_db(volume: i32) -> i32 {
    if volume <= 0 {
        return -10000;
    }
    let value = ((f64::from(volume) / 256.0).log10() * 40.0 * 100.0).trunc();
    (value as i32).clamp(-10000, 0)
}

pub(super) fn pan_db(pan: i32) -> i32 {
    let pan = if (0..=512).contains(&pan) { pan } else { 256 };
    if pan > 256 {
        -volume_db(512 - pan)
    } else {
        volume_db(pan)
    }
}

pub(super) fn frequency(rate: u32, pitch: i32) -> u32 {
    let rate = rate as i32;
    let pitch = if (0..=512).contains(&pitch) {
        pitch
    } else {
        256
    };
    rate.wrapping_add(pitch.wrapping_sub(256).wrapping_mul(rate / 2) / 256) as u32
}

impl Node {
    pub(super) fn output_create(
        &self,
        id: &[u8],
        version: u32,
        host: &mut impl Host,
    ) -> Result<(), Fault> {
        buffer(
            host,
            id,
            SoundBuffer::Create {
                file: &self.file,
                bytes: self.ring_bytes(version) as u64,
                private_wave: self.uses_private_wave(version),
            },
        )
    }

    pub(super) fn output_half(
        &self,
        id: &[u8],
        version: u32,
        offset: i64,
        host: &mut impl Host,
    ) -> Result<bool, Fault> {
        if !host.sound_output_enabled() {
            return Ok(true);
        }
        let half = self.ring_bytes(version) / 2;
        let mut valid = true;
        if !self.uses_private_wave(version) {
            self.pcm.visit(offset, half, |_, source, bytes| {
                if valid && let Some(source) = source {
                    valid = host
                        .sound_output_read_buffer(id, &self.file.name, source, bytes)
                        .map_err(Fault::Host)?;
                }
                Ok(())
            })?;
        }
        if !valid {
            return Ok(false);
        }
        buffer(
            host,
            id,
            SoundBuffer::Lock {
                offset: offset as u64,
                bytes: half as u64,
                flags: 0,
            },
        )?;
        self.pcm.visit(offset, half, |offset, source, bytes| {
            buffer(
                host,
                id,
                SoundBuffer::Write {
                    offset,
                    source,
                    bytes,
                },
            )
        })?;
        buffer(
            host,
            id,
            SoundBuffer::Unlock {
                first_bytes: half as u64,
                second_bytes: 0,
            },
        )?;
        Ok(true)
    }

    pub(super) fn output_pan(&self, id: &[u8], host: &mut impl Host) -> Result<(), Fault> {
        if self.buffer {
            buffer(host, id, SoundBuffer::Pan(pan_db(self.pan)))?;
        }
        Ok(())
    }

    pub(super) fn output_frequency(&self, id: &[u8], host: &mut impl Host) -> Result<(), Fault> {
        // A missing native buffer can be dereferenced here. The host retains
        // its safe no-buffer policy instead of reproducing that fault.
        if self.buffer {
            buffer(
                host,
                id,
                SoundBuffer::Frequency(frequency(self.file.sample_rate, self.pitch)),
            )?;
        }
        Ok(())
    }

    pub(super) fn output_play(&self, id: &[u8], host: &mut impl Host) -> Result<(), Fault> {
        if self.buffer {
            buffer(
                host,
                id,
                SoundBuffer::Play {
                    reserved: 0,
                    priority: 0,
                    flags: 1,
                },
            )?;
        }
        Ok(())
    }

    pub(super) fn observe_cursor(
        &mut self,
        id: &[u8],
        now: i64,
        version: u32,
        host: &mut impl Host,
    ) -> Result<(), Fault> {
        if !host.owns_sound_cursor() {
            return self.advance_cursor(now, version);
        }
        self.position_tick = now;
        if self.playing()
            && self.buffer
            && let Some(cursor) = host.sound_cursor(id).map_err(Fault::Host)?
        {
            if cursor.bytes >= self.ring_bytes(version) as u64 || cursor.fraction >= 1000 {
                return Err(Fault::Invalid("sound output cursor"));
            }
            self.ring_position = cursor.bytes as i64;
            self.frame_fraction = i64::from(cursor.fraction);
        }
        Ok(())
    }

    /// Nothing for a part of the ring that was never written.
    pub(super) fn output_sample(
        &self,
        id: &[u8],
        displacement: u64,
        version: u32,
        host: &mut impl Host,
    ) -> Result<Option<SoundSamplePosition>, Fault> {
        if !self.buffer {
            return Ok(Some(SoundSamplePosition::Unavailable));
        }
        buffer(
            host,
            id,
            SoundBuffer::GetCurrentPosition {
                play: true,
                write: false,
            },
        )?;
        if !host.owns_sound_cursor()
            && !self.uses_private_wave(version)
            && let Some(position) = host.sound_position(id).map_err(Fault::Host)?
        {
            return Ok(Some(match position.sample {
                SoundSamplePosition::SourceByte(byte) => byte
                    .checked_add(displacement)
                    .map(SoundSamplePosition::SourceByte)
                    .unwrap_or(SoundSamplePosition::Unavailable),
                sample => sample,
            }));
        }
        let cursor = if host.owns_sound_cursor() {
            host.sound_cursor(id).map_err(Fault::Host)?
        } else {
            Some(SoundCursor {
                bytes: self.ring_position as u64,
                fraction: self.frame_fraction as u16,
            })
        };
        let Some(cursor) = cursor else {
            return Ok(Some(SoundSamplePosition::Unavailable));
        };
        let align = self.block_align() as u64;
        let ring = self.ring_bytes(version) as u64;
        if cursor.bytes >= ring || cursor.fraction >= 1000 {
            return Err(Fault::Invalid("sound output cursor"));
        }
        buffer(
            host,
            id,
            SoundBuffer::Lock {
                offset: cursor.bytes,
                bytes: align,
                flags: 0,
            },
        )?;
        let first = align.min(ring - cursor.bytes);
        buffer(
            host,
            id,
            SoundBuffer::Unlock {
                first_bytes: first,
                second_bytes: align - first,
            },
        )?;
        if first < align {
            return Ok(Some(SoundSamplePosition::Unavailable));
        }
        if self.uses_private_wave(version) && self.prepared {
            return Ok(Some(SoundSamplePosition::SourceByte(0)));
        }
        let Some(byte) = cursor
            .bytes
            .checked_add(displacement)
            .filter(|&byte| byte < ring)
        else {
            return Ok(Some(SoundSamplePosition::Unavailable));
        };
        Ok(self.pcm.source_at(byte as i64).map(|source| match source {
            Some(source) => SoundSamplePosition::SourceByte(source as u64),
            None => SoundSamplePosition::Silence,
        }))
    }
}

impl Runtime {
    pub(super) fn output_unreached(&self, id: &[u8], failures: &[Vec<u8>]) -> bool {
        failures.iter().any(|failed| {
            if id != failed && descendant(id, failed) {
                return true;
            }
            let parent = names::parents(failed).last().unwrap_or_default();
            let sibling = names::parents(id)
                .chain([id])
                .find(|name| name.len() > parent.len());
            id.starts_with(parent)
                && sibling.is_some_and(|sibling| self.rank(sibling) > self.rank(failed))
        })
    }

    /// Native recursive order, including groups with no playback buffer.
    pub(super) fn output_order(
        &self,
        select: impl Fn(&[u8]) -> bool,
    ) -> Result<Vec<Vec<u8>>, Fault> {
        let mut result = Vec::new();
        result
            .try_reserve(self.order.len())
            .map_err(Fault::Allocation)?;
        for id in &self.order {
            if select(id) {
                result.push(names::bytes(id)?);
            }
        }
        result.sort_by(|a, b| {
            names::parents(a)
                .chain([a.as_slice()])
                .map(|id| self.rank(id))
                .cmp(
                    names::parents(b)
                        .chain([b.as_slice()])
                        .map(|id| self.rank(id)),
                )
        });
        Ok(result)
    }

    pub(super) fn output_tick(&mut self, host: &mut impl Host) -> Result<(), Fault> {
        self.output_attach(host)?;
        emit(host, SoundOutput::Advance { audio_ms: self.now })
    }

    fn output_attach(&mut self, host: &mut impl Host) -> Result<(), Fault> {
        if !host.sound_output_enabled() || self.output_attached {
            return Ok(());
        }
        self.output_attached = true;
        for id in self.output_order(|id| self.nodes[id].buffer)? {
            let node = &self.nodes[&id];
            node.output_create(&id, self.version, host)?;
            if node.prepared {
                node.output_half(&id, self.version, 0, host)?;
            }
            self.output_apply_volume(&id, 0, None, false, host)?;
            let node = &self.nodes[&id];
            node.output_pan(&id, host)?;
            if node.playing() {
                node.output_play(&id, host)?;
            }
        }
        Ok(())
    }

    fn output_factor(&self, id: &[u8], old: Option<(&[u8], i32)>) -> i32 {
        let mut factor = None;
        for name in names::parents(id).chain([id]) {
            let Some(node) = self.nodes.get(name) else {
                continue;
            };
            let volume = old
                .filter(|(id, _)| *id == name)
                .map_or(node.volume, |(_, volume)| volume);
            let own = if node.enabled == 1 { volume } else { 0 };
            factor = Some(match factor {
                None => own,
                Some(parent) => own.wrapping_mul(parent) >> 8,
            });
        }
        factor.unwrap_or(256)
    }

    fn output_volume(
        &self,
        id: &[u8],
        value: i32,
        force_buffer: bool,
        host: &mut impl Host,
    ) -> Result<(), Fault> {
        if let Some(node) = self.nodes.get(id)
            && (node.buffer || force_buffer)
        {
            let value = if self.version == 247 && node.enabled == 0 {
                0
            } else {
                value
            };
            buffer(host, id, SoundBuffer::Volume(volume_db(value)))?;
        }
        Ok(())
    }

    pub(super) fn output_apply_volume(
        &self,
        id: &[u8],
        value: i32,
        old: Option<(&[u8], i32)>,
        force_buffer: bool,
        host: &mut impl Host,
    ) -> Result<(), Fault> {
        if !host.sound_output_enabled() {
            return Ok(());
        }
        if self.version != 247 && names::is_group(id) {
            for child in self.output_order(|child| child != id && descendant(child, id))? {
                self.output_volume(&child, self.output_factor(&child, old), false, host)?;
            }
        } else {
            let value = if self.version != 247 {
                names::parents(id).last().map_or(value, |parent| {
                    value.wrapping_mul(self.output_factor(parent, old)) >> 8
                })
            } else {
                value
            };
            self.output_volume(id, value, force_buffer, host)?;
        }
        Ok(())
    }

    pub(super) fn output_fades(&mut self, host: &mut impl Host) -> Result<(), Fault> {
        for id in self.output_order(|id| self.active.iter().any(|active| active == id))? {
            let node = self
                .nodes
                .get_mut(&id)
                .ok_or(Fault::Invalid("sound output node"))?;
            let (volume, had_buffer) = (node.volume, node.buffer);
            let changed = node.fade(self.now, self.version).0;
            let released = had_buffer && !node.buffer;
            if let Some(value) = changed {
                self.output_apply_volume(&id, value, Some((&id, volume)), had_buffer, host)?;
            }
            if released {
                stop_release(host, &id)?;
            }
        }
        Ok(())
    }

    pub(super) fn output_start(
        &self,
        id: &[u8],
        resume: bool,
        host: &mut impl Host,
    ) -> Result<(), Fault> {
        if !host.sound_output_enabled() {
            return Ok(());
        }
        let node = self
            .nodes
            .get(id)
            .ok_or(Fault::Invalid("sound output node"))?;
        self.output_apply_volume(id, if resume { node.target } else { 0 }, None, false, host)?;
        node.output_pan(id, host)?;
        if resume {
            node.output_frequency(id, host)?;
        }
        node.output_play(id, host)
    }

    pub(super) fn output_remove(&mut self, id: &[u8], host: &mut impl Host) -> Result<(), Fault> {
        if !host.sound_output_enabled() {
            return Ok(());
        }
        let mut targets = self.output_order(|key| key == id || descendant(key, id))?;
        targets.sort_by(|a, b| {
            if a != b && descendant(a, b) {
                std::cmp::Ordering::Less
            } else if a != b && descendant(b, a) {
                std::cmp::Ordering::Greater
            } else {
                names::parents(a)
                    .chain([a.as_slice()])
                    .map(|id| self.rank(id))
                    .cmp(
                        names::parents(b)
                            .chain([b.as_slice()])
                            .map(|id| self.rank(id)),
                    )
            }
        });
        for key in targets {
            if self.nodes[&key].state != 0 {
                self.output_apply_volume(&key, 0, None, false, host)?;
                if self.nodes[&key].buffer {
                    stop_release(host, &key)?;
                    // Native SOUNDEND unlinks each child before stopping its
                    // parent. It must no longer receive a group gain refresh.
                    self.nodes
                        .get_mut(&key)
                        .ok_or(Fault::Invalid("sound output node"))?
                        .buffer = false;
                }
            }
            host.sound_output_dispose(&key).map_err(Fault::Host)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;
