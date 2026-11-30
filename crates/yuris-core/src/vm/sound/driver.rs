//! A host may own the sound runtime on a thread independent of the VM.

use super::{Bytes, Decoded, Fault, Host, state};

/// Already evaluated and validated operands, with a normalized object ID.
#[derive(Clone, Debug)]
pub enum SoundRequest {
    Set {
        id: Vec<u8>,
        file: Option<Vec<u8>>,
        numbers: Vec<(Vec<u8>, i64)>,
    },
    Remove(Vec<u8>),
    Query {
        id: Vec<u8>,
        fields: Vec<Vec<u8>>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundValue {
    Integer(i64),
    File(Vec<u8>),
}

/// Empty means no result write; None means the missing-node zero/empty result.
pub type SoundReply = Vec<Option<SoundValue>>;

pub trait SoundDriver {
    fn request(&mut self, request: SoundRequest) -> Result<SoundReply, Fault>;
}

/// The same command queue and worker used by the VM, owned by a live host.
/// It contains no window or device, and never calls the VM thread.
pub struct SoundRuntime {
    runtime: state::Runtime,
    now: i64,
}

impl SoundRuntime {
    pub fn window_state(&mut self, background: bool, active: bool, forced: bool) {
        self.runtime.window_state(background, active, forced);
    }
    pub fn new(version: u32, enabled: bool) -> Result<Self, Fault> {
        Self::new_at(version, enabled, 0)
    }

    /// Initialize a newly available device at the current live clock. This
    /// creates a new runtime; it must not replace one with existing voices.
    pub fn new_at(version: u32, enabled: bool, now: i64) -> Result<Self, Fault> {
        let mut runtime = state::Runtime::new(version, enabled)?;
        runtime.clock_origin(now);
        Ok(Self { runtime, now })
    }

    /// A monotonic millisecond clock drives both output and buffer cursors.
    pub fn advance(&mut self, now: i64, host: &mut impl Host) -> Result<(), Fault> {
        if now < self.now {
            return Err(Fault::Invalid("sound clock moved backwards"));
        }
        state::output::emit(
            host,
            super::SoundOutput::Interval {
                audio_ms: now,
                game_ms: now,
            },
        )?;
        self.runtime.advance(now, host)?;
        self.now = now;
        Ok(())
    }

    pub fn request(
        &mut self,
        request: SoundRequest,
        host: &mut impl Host,
    ) -> Result<SoundReply, Fault> {
        match request {
            SoundRequest::Set { id, file, numbers } => {
                let input = Decoded {
                    id: None,
                    file: file.as_deref().map(Bytes::Borrowed),
                    numbers: numbers
                        .iter()
                        .map(|(key, value)| (key.as_slice(), *value))
                        .collect(),
                    output: None,
                };
                self.runtime.command(&id, &input, host)?;
                Ok(Vec::new())
            }
            SoundRequest::Remove(id) => {
                self.runtime.remove(&id, host)?;
                Ok(Vec::new())
            }
            SoundRequest::Query { id, fields } => {
                if !self.runtime.exists(&id) {
                    return Ok(vec![None]);
                }
                let mut reply = Vec::new();
                reply
                    .try_reserve_exact(fields.len())
                    .map_err(Fault::Allocation)?;
                for field in fields {
                    reply.push(Some(if field == b"FILE" {
                        SoundValue::File(self.runtime.filename(&id).unwrap_or_default().to_vec())
                    } else {
                        SoundValue::Integer(self.runtime.query(&id, &field, host)?)
                    }));
                }
                Ok(reply)
            }
        }
    }
}
