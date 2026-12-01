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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::{Site, SoundAsset, SoundFile, SoundOutput};
    use std::io;

    #[derive(Default)]
    struct Silent {
        intervals: usize,
        output: bool,
        advances: Vec<i64>,
    }
    impl Host for Silent {
        fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
            Ok(())
        }
        fn sound_output_enabled(&self) -> bool {
            self.output
        }
        fn sound_output(&mut self, event: SoundOutput<'_>) -> io::Result<()> {
            if matches!(event, SoundOutput::Interval { .. }) {
                self.intervals += 1;
            }
            if let SoundOutput::Advance { audio_ms } = event {
                self.advances.push(audio_ms);
            }
            Ok(())
        }
        fn sound_asset(&mut self, name: &[u8]) -> io::Result<SoundAsset> {
            Ok(SoundAsset::Loaded(SoundFile {
                name: name.to_vec(),
                file_type: 2,
                codec: 0,
                channels: 1,
                bits_per_sample: 16,
                sample_rate: 1000,
                frames: 4000,
                total_ms: 4000,
            }))
        }
    }
    fn snapshot(runtime: &mut SoundRuntime, host: &mut Silent) -> SoundReply {
        runtime
            .request(
                SoundRequest::Query {
                    id: b"voice".to_vec(),
                    fields: [b"TIME".as_slice(), b"VOLUME", b"LOOPCOUNT", b"PLAY"]
                        .into_iter()
                        .map(<[u8]>::to_vec)
                        .collect(),
                },
                host,
            )
            .unwrap()
    }
    fn paused_new_play(version: u32, short: bool) -> SoundReply {
        let mut runtime = SoundRuntime::new(version, true).unwrap();
        let mut host = Silent::default();
        runtime.advance(200, &mut host).unwrap();
        runtime.window_state(false, false, false);
        runtime.advance(220, &mut host).unwrap();
        fade_voice(&mut runtime, &mut host);
        if short {
            for now in (240..=12440).step_by(20) {
                runtime.advance(now, &mut host).unwrap();
            }
        } else {
            runtime.advance(12440, &mut host).unwrap();
        }
        snapshot(&mut runtime, &mut host)
    }
    fn fade_voice(runtime: &mut SoundRuntime, host: &mut Silent) {
        runtime
            .request(
                SoundRequest::Set {
                    id: b"voice".to_vec(),
                    file: Some(b"tone.wav".to_vec()),
                    numbers: [(b"PLAY".as_slice(), 1), (b"FADE", 1000), (b"VOLUME", 173)]
                        .into_iter()
                        .map(|(k, v)| (k.to_vec(), v))
                        .collect(),
                },
                host,
            )
            .unwrap();
    }

    #[test]
    fn play_retry_is_selected_once_before_the_live_runtime_starts() {
        use crate::vm::SoundPlayRetry::{Acknowledge, Retry};
        for (first, later, expected, advance_first) in [
            (Some(Acknowledge), Retry, 0, false),
            (Some(Retry), Acknowledge, 1, false),
            (None, Retry, 0, true),
            (None, Retry, 0, false),
        ] {
            let mut runtime = SoundRuntime::new(555, false).unwrap();
            let mut host = Silent::default();
            if let Some(first) = first {
                runtime.set_play_retry(first);
            } else if advance_first {
                runtime.advance(0, &mut host).unwrap();
            } else {
                runtime
                    .request(
                        SoundRequest::Query {
                            id: b"missing".to_vec(),
                            fields: vec![b"PLAY".to_vec()],
                        },
                        &mut host,
                    )
                    .unwrap();
            }
            runtime.set_play_retry(later);
            fade_voice(&mut runtime, &mut host);
            for play in [0, 1] {
                runtime
                    .request(
                        SoundRequest::Set {
                            id: b"voice".to_vec(),
                            file: None,
                            numbers: vec![(b"PLAY".to_vec(), play), (b"FADE".to_vec(), 1000)],
                        },
                        &mut host,
                    )
                    .unwrap();
            }
            runtime.set_play_retry(later);
            assert_eq!(
                snapshot(&mut runtime, &mut host)[3],
                Some(SoundValue::Integer(expected))
            );
        }
    }
    #[test]
    fn default_background_execution_keeps_time_and_fade_running_while_inactive() {
        for version in [247, 290, 481, 500, 555] {
            let mut runtime = SoundRuntime::new(version, true).unwrap();
            let mut host = Silent::default();
            runtime.window_state(true, true, false);
            fade_voice(&mut runtime, &mut host);
            runtime.advance(200, &mut host).unwrap();
            runtime.window_state(true, false, false);
            runtime.advance(420, &mut host).unwrap();
            // slope=trunc(173*1024/1000)=177; trunc(420*177/1024)=72.
            assert_eq!(
                snapshot(&mut runtime, &mut host),
                [420, 72, 0, 1].map(|n| Some(SoundValue::Integer(n))),
                "{version}"
            );
        }
    }
    fn compare_paused_new_play(version: u32) {
        let short = paused_new_play(version, true);
        assert_eq!(short, [0, 256, 0, 1].map(|n| Some(SoundValue::Integer(n))));
        assert_eq!(paused_new_play(version, false), short);
    }
    #[test]
    fn paused_new_play_long_wait_290() {
        compare_paused_new_play(290);
    }
    #[test]
    fn paused_new_play_long_wait_481() {
        compare_paused_new_play(481);
    }
    #[test]
    fn paused_new_play_long_wait_500() {
        compare_paused_new_play(500);
    }
    #[test]
    fn paused_new_play_long_wait_555() {
        compare_paused_new_play(555);
    }

    #[test]
    fn clock_origin_does_not_preplay_a_new_device_and_backward_time_emits_nothing() {
        let mut host = Silent {
            output: true,
            ..Silent::default()
        };
        let mut runtime = SoundRuntime::new_at(247, true, 12340).unwrap();
        runtime.advance(12340, &mut host).unwrap();
        assert_eq!(
            host.advances,
            [12340],
            "initialization emits no historical output ticks"
        );
        assert_eq!(
            runtime
                .request(
                    SoundRequest::Query {
                        id: b"YU-RIS_SYSTEM_MUTE_999999999".to_vec(),
                        fields: vec![b"LOOPCOUNT".to_vec()]
                    },
                    &mut host
                )
                .unwrap(),
            [Some(SoundValue::Integer(0))]
        );
        let intervals = host.intervals;
        assert_eq!(intervals, 1);
        assert!(runtime.advance(12339, &mut host).is_err());
        assert_eq!(host.intervals, intervals);
    }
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
    play_retry_fixed: bool,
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
        Ok(Self {
            runtime,
            now,
            play_retry_fixed: false,
        })
    }

    /// Select once, before the first advance or request. Later calls do nothing.
    /// Other script versions retain their native completion rules.
    pub fn set_play_retry(&mut self, play_retry: super::SoundPlayRetry) {
        if !self.play_retry_fixed {
            self.runtime.set_play_retry(play_retry);
            self.play_retry_fixed = true;
        }
    }

    /// A monotonic millisecond clock drives both output and buffer cursors.
    pub fn advance(&mut self, now: i64, host: &mut impl Host) -> Result<(), Fault> {
        self.play_retry_fixed = true;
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
        self.play_retry_fixed = true;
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
