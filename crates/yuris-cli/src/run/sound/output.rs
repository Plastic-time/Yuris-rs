use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{self, BufWriter, Write};

use yuris_core::vm::{SoundBuffer, SoundCursor, SoundFile, SoundOutput};
use yuris_host::{AudioMixer, PcmWaveWriter};

use super::{Assets, Decoded, SoundHost};
use crate::run::render::partial::Partial;

pub(super) struct Output {
    mixer: AudioMixer,
    sources: BTreeMap<Vec<u8>, (SoundFile, bool)>,
    wave: Sink,
    prepared: VecDeque<Prepared>,
    prepared_bytes: usize,
    // After the writer, which has the file open.
    partial: Option<Partial>,
    #[cfg(any(windows, test))]
    decoders: BTreeMap<Vec<u8>, Decoded>,
}

enum Sink {
    Wave(PcmWaveWriter<BufWriter<File>>),
    #[cfg(any(windows, test))]
    Live(Vec<u8>),
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Wave(wave) => wave.write(bytes),
            #[cfg(any(windows, test))]
            Self::Live(pcm) => pcm.write(bytes),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Wave(wave) => wave.flush(),
            #[cfg(any(windows, test))]
            Self::Live(_) => Ok(()),
        }
    }
}

struct Prepared {
    name: Vec<u8>,
    source: u64,
    bytes: Vec<u8>,
}

/// Sixteen large sources at once, and no more than an ordinary machine has.
#[cfg(any(windows, test))]
const LIVE_DECODER_BUDGET: usize = 512 * 1024 * 1024;

#[cfg(test)]
impl Output {
    pub(in crate::run::sound) fn live_decoder_count(&self) -> usize {
        self.decoders.len()
    }
}

#[cfg(any(windows, test))]
impl Output {
    pub(in crate::run::sound) fn live_decoders(&self) -> impl Iterator<Item = &Decoded> {
        self.decoders.values()
    }

    /// Buffers of one file share its bytes, which count once.
    pub(in crate::run::sound) fn live_decoder_resident(&self) -> usize {
        let mut files: Vec<*const [u8]> = Vec::new();
        let mut bytes = 0;
        for decoded in self.decoders.values() {
            bytes += decoded.resident_bytes();
            if let Some(decoder) = &decoded.decoder {
                let file = std::sync::Arc::as_ptr(decoder.encoded());
                if files.contains(&file) {
                    bytes -= decoder.encoded().len();
                } else {
                    files.push(file);
                }
            }
        }
        bytes
    }

    /// Other buffers read their file again when their turn comes.
    fn trim_live_decoders(&mut self, keep: &[u8], budget: usize) -> io::Result<()> {
        while self.live_decoder_resident() > budget {
            let other = self.decoders.keys().find(|id| *id != keep).cloned();
            let Some(other) = other else {
                self.decoders.remove(keep);
                return Err(io::Error::other("live decoder allocation limit"));
            };
            self.decoders.remove(&other);
        }
        Ok(())
    }
}

impl SoundHost {
    pub(in crate::run) fn export(&mut self, partial: Partial) -> io::Result<()> {
        // All five inspected versions leave the primary format to the system.
        // A fixed offline rate was selected as an explicit host policy.
        let rate = 44100;
        self.output = Some(Output {
            mixer: AudioMixer::new(rate).map_err(io::Error::other)?,
            sources: BTreeMap::new(),
            wave: Sink::Wave(PcmWaveWriter::new(BufWriter::new(partial.open()?), rate)?),
            prepared: VecDeque::new(),
            prepared_bytes: 0,
            partial: Some(partial),
            #[cfg(any(windows, test))]
            decoders: BTreeMap::new(),
        });
        Ok(())
    }

    #[cfg(any(windows, test))]
    pub(in crate::run) fn live_output(&mut self) -> io::Result<()> {
        self.output = Some(Output {
            mixer: AudioMixer::new(yuris_host::OUTPUT_RATE).map_err(io::Error::other)?,
            sources: BTreeMap::new(),
            wave: Sink::Live(Vec::new()),
            partial: None,
            prepared: VecDeque::new(),
            prepared_bytes: 0,
            decoders: BTreeMap::new(),
        });
        Ok(())
    }

    #[cfg(any(windows, test))]
    pub(in crate::run) fn take_live_pcm(&mut self) -> Vec<u8> {
        match self.output.as_mut().map(|output| &mut output.wave) {
            Some(Sink::Live(pcm)) => std::mem::take(pcm),
            _ => Vec::new(),
        }
    }

    #[cfg(any(windows, test))]
    pub(in crate::run) fn output_read_buffer(
        &mut self,
        assets: &mut Assets,
        id: &[u8],
        name: &[u8],
        source: u64,
        bytes: u64,
    ) -> io::Result<bool> {
        self.output_read_buffer_with_budget(assets, id, name, source, bytes, LIVE_DECODER_BUDGET)
    }

    #[cfg(any(windows, test))]
    fn output_read_buffer_with_budget(
        &mut self,
        assets: &mut Assets,
        id: &[u8],
        name: &[u8],
        source: u64,
        bytes: u64,
        decoder_budget: usize,
    ) -> io::Result<bool> {
        if !self
            .output
            .as_ref()
            .is_some_and(|output| matches!(output.wave, Sink::Live(_)))
        {
            return self.output_read(assets, name, source, bytes);
        }
        let file = super::canonical_name(name)?;
        let decoders = &self.output.as_ref().unwrap().decoders;
        if decoders.get(id).is_none_or(|old| old.name != file) {
            let decoded = self.read_decoder(assets, file, decoder_budget)?;
            let output = self.output.as_mut().unwrap();
            output.decoders.insert(id.to_vec(), decoded);
            output.trim_live_decoders(id, decoder_budget)?;
        }
        let output = self.output.as_mut().unwrap();
        let count = usize::try_from(bytes)
            .ok()
            .filter(|&n| n <= (64 * 1024 * 1024usize).saturating_sub(output.prepared_bytes))
            .ok_or_else(|| io::Error::other("sound prefill allocation limit"))?;
        let mut raw = Vec::new();
        raw.try_reserve_exact(count).map_err(io::Error::other)?;
        raw.resize(count, 0);
        let result = output
            .decoders
            .get_mut(id)
            .unwrap()
            .read_raw(source, &mut raw);
        output.trim_live_decoders(id, decoder_budget)?;
        if result.is_err() {
            output.prepared.clear();
            output.prepared_bytes = 0;
            return Ok(false);
        }
        output.prepared_bytes += count;
        output.prepared.push_back(Prepared {
            name: name.to_vec(),
            source,
            bytes: raw,
        });
        Ok(true)
    }

    pub(in crate::run) fn output_enabled(&self) -> bool {
        self.output.is_some()
    }

    /// Codec failure is a false result; asset I/O remains an io::Error. PCM is
    /// prepared before Lock so a failed half never overwrites a playing ring.
    pub(in crate::run) fn output_read(
        &mut self,
        assets: &mut Assets,
        name: &[u8],
        source: u64,
        bytes: u64,
    ) -> io::Result<bool> {
        let Some(output) = &self.output else {
            return Ok(true);
        };
        let count = usize::try_from(bytes)
            .ok()
            .filter(|&n| n <= (64 * 1024 * 1024usize).saturating_sub(output.prepared_bytes))
            .ok_or_else(|| io::Error::other("sound prefill allocation limit"))?;
        let mut raw = Vec::new();
        raw.try_reserve_exact(count).map_err(io::Error::other)?;
        raw.resize(count, 0);
        let result = self.decode(assets, name)?.read_raw(source, &mut raw);
        let output = self
            .output
            .as_mut()
            .ok_or_else(|| io::Error::other("missing sound output"))?;
        if result.is_err() {
            output.prepared.clear();
            output.prepared_bytes = 0;
            return Ok(false);
        }
        output.prepared_bytes += count;
        output.prepared.push_back(Prepared {
            name: name.to_vec(),
            source,
            bytes: raw,
        });
        Ok(true)
    }

    pub(in crate::run) fn cursor(&self, id: &[u8]) -> Option<SoundCursor> {
        let (bytes, fraction) = self.output.as_ref()?.mixer.cursor(id)?;
        Some(SoundCursor { bytes, fraction })
    }

    pub(in crate::run) fn output(&mut self, event: SoundOutput<'_>) -> io::Result<()> {
        match &mut self.output {
            Some(output) => output_event(output, event),
            None => Ok(()),
        }
    }

    pub(in crate::run) fn dispose_output(&mut self, id: &[u8]) {
        if let Some(output) = &mut self.output {
            output.mixer.release(id);
            output.sources.remove(id);
            #[cfg(any(windows, test))]
            output.decoders.remove(id);
        }
    }

    pub(in crate::run) fn finish_output(&mut self) -> io::Result<Option<Partial>> {
        let Some(output) = self.output.take() else {
            return Ok(None);
        };
        match output.wave {
            Sink::Wave(wave) => {
                wave.finish()?;
            }
            #[cfg(any(windows, test))]
            Sink::Live(_) => {}
        }
        Ok(output.partial)
    }
}
fn output_event(output: &mut Output, event: SoundOutput<'_>) -> io::Result<()> {
    match event {
        SoundOutput::Interval { audio_ms, game_ms } => {
            let exporting = matches!(output.wave, Sink::Wave(_));
            let frames = u64::try_from(game_ms)
                .ok()
                .and_then(|ms| ms.checked_mul(u64::from(output.mixer.sample_rate())))
                .map(|samples| samples.div_ceil(1000));
            if exporting && frames.is_none_or(|frames| frames > u64::from(u32::MAX - 36) / 4) {
                return Err(io::Error::other(
                    "sound export exceeds the RIFF duration limit",
                ));
            }
            output
                .mixer
                .interval(audio_ms, game_ms)
                .map_err(io::Error::other)
        }
        SoundOutput::Advance { audio_ms } => output.mixer.advance(audio_ms, &mut output.wave),
        SoundOutput::Buffer { id, operation } => {
            match operation {
                SoundBuffer::Create {
                    file,
                    bytes,
                    private_wave,
                } => {
                    #[cfg(any(windows, test))]
                    output.decoders.remove(id);
                    let bytes = usize::try_from(bytes)
                        .map_err(|_| io::Error::other("sound ring size overflow"))?;
                    output
                        .mixer
                        .create(
                            id,
                            file.sample_rate,
                            file.channels,
                            file.bits_per_sample,
                            bytes,
                        )
                        .map_err(io::Error::other)?;
                    output
                        .sources
                        .insert(id.to_vec(), (file.clone(), private_wave));
                }
                SoundBuffer::Release => {
                    output.mixer.release(id);
                    output.sources.remove(id);
                    #[cfg(any(windows, test))]
                    output.decoders.remove(id);
                }
                SoundBuffer::Write {
                    offset,
                    source,
                    bytes,
                } => {
                    let (file, private) = output
                        .sources
                        .get(id)
                        .ok_or_else(|| io::Error::other("sound write before create"))?;
                    let (file, private) = (file.clone(), *private);
                    let mut offset = usize::try_from(offset)
                        .map_err(|_| io::Error::other("sound ring offset overflow"))?;
                    let mut left = usize::try_from(bytes)
                        .map_err(|_| io::Error::other("sound write size overflow"))?;
                    if let Some(source) = source.filter(|_| !private) {
                        let prepared = output
                            .prepared
                            .pop_front()
                            .ok_or_else(|| io::Error::other("sound write without prepared PCM"))?;
                        output.prepared_bytes -= prepared.bytes.len();
                        if prepared.name != file.name
                            || prepared.source != source
                            || prepared.bytes.len() != left
                        {
                            return Err(io::Error::other(
                                "sound prefill and write intervals differ",
                            ));
                        }
                        output
                            .mixer
                            .write(id, offset, &prepared.bytes)
                            .map_err(io::Error::other)?;
                        return Ok(());
                    }
                    let fill = if source.is_some() && file.bits_per_sample == 8 {
                        128
                    } else {
                        0
                    };
                    let raw = [fill; 8192];
                    while left != 0 {
                        let take = left.min(raw.len());
                        output
                            .mixer
                            .write(id, offset, &raw[..take])
                            .map_err(io::Error::other)?;
                        offset += take;
                        left -= take;
                    }
                }
                SoundBuffer::Volume(db) => {
                    output.mixer.volume(id, db);
                }
                SoundBuffer::Pan(db) => {
                    output.mixer.pan(id, db);
                }
                SoundBuffer::Frequency(hz) => {
                    output.mixer.frequency(id, hz);
                }
                SoundBuffer::Play { .. } => output.mixer.play(id),
                SoundBuffer::Stop => output.mixer.stop(id),
                SoundBuffer::Lock { .. }
                | SoundBuffer::Unlock { .. }
                | SoundBuffer::GetCurrentPosition { .. } => {}
            }
            Ok(())
        }
    }
}

impl Decoded {
    /// Convert just the requested raw byte interval. Half-ring writes may cut
    /// through a PCM frame, so neither endpoint is assumed aligned.
    fn read_raw(&mut self, byte: u64, output: &mut [u8]) -> Result<(), String> {
        let decoder = self.decoder.as_mut().ok_or("sound decoding failed")?;
        let channels = usize::from(decoder.info().channels);
        let width = usize::from(decoder.info().bits_per_sample / 8);
        let align = channels * width;
        if align == 0 || !matches!(width, 1..=4) {
            return Err("unsupported sound ring format".into());
        }
        let frame = byte / align as u64;
        let mut skip = (byte % align as u64) as usize;
        if decoder.position() != frame {
            decoder.seek_frame(frame)?;
        }
        let mut pcm = vec![0i16; channels * 2048];
        let mut destination = 0;
        while destination < output.len() {
            let wanted = (output.len() - destination + skip)
                .div_ceil(align)
                .min(2048);
            let frames = decoder.read_frames(&mut pcm[..wanted * channels])?;
            if frames == 0 {
                return Err("sound source ended inside a ring write".into());
            }
            for sample in pcm[..frames * channels].iter().copied() {
                // The decoder keeps the high 16 bits of wider samples.
                let [low, high] = sample.to_le_bytes();
                let raw = match width {
                    1 => [0, 0, 0, high ^ 0x80],
                    _ => [0, 0, low, high],
                };
                for value in &raw[4 - width..] {
                    if skip != 0 {
                        skip -= 1;
                    } else if let Some(place) = output.get_mut(destination) {
                        *place = *value;
                        destination += 1;
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Scratch, host, loaded, wave};
    use super::*;

    fn fixture() -> (Scratch, SoundHost, Assets, SoundFile) {
        let dir = Scratch::new();
        dir.loose("tone.wav", &wave(1, 16, 1000, &[0x35, 0x12, 0x98, 0xed]));
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        let file = loaded(host.asset(&mut assets, b"tone.wav").unwrap());
        host.export(Partial::unchecked(dir.0.join("out.wav")).unwrap())
            .unwrap();
        (dir, host, assets, file)
    }

    #[test]
    fn prepared_budget_accepts_exact_remaining_bytes_and_late_eof_discards_prefix() {
        let (_dir, mut host, mut assets, file) = fixture();
        assert_eq!(host.output.as_ref().unwrap().prepared_bytes, 0);
        host.output.as_mut().unwrap().prepared_bytes = 64 * 1024 * 1024 - 2;
        assert!(host.output_read(&mut assets, &file.name, 0, 2).unwrap());
        assert_eq!(
            host.output.as_ref().unwrap().prepared_bytes,
            64 * 1024 * 1024
        );
        assert!(host.output_read(&mut assets, &file.name, 0, 1).is_err());
        assert!(
            host.output_read(&mut assets, &file.name, 0, u64::MAX)
                .is_err()
        );
        // The real source has two frames. Reading from its EOF returns zero,
        // which is a codec failure for a ring write and clears a prepared prefix.
        host.output.as_mut().unwrap().prepared_bytes = 2;
        assert!(!host.output_read(&mut assets, &file.name, 4, 2).unwrap());
        let output = host.output.as_ref().unwrap();
        assert_eq!(output.prepared_bytes, 0);
        assert!(output.prepared.is_empty());
    }

    #[test]
    fn live_decoder_budget_checks_setup_remaining_encoded_bytes_and_read_growth() {
        let (dir, mut host, mut assets, file) = fixture();
        host.live_output().unwrap();
        let before = host
            .read_decoder(
                &mut assets,
                file.name.clone(),
                super::super::MAX_AUDIO_BYTES,
            )
            .unwrap()
            .resident_bytes();
        assert!(before > 48);
        // The encoded WAV fits, but its decoder and name exceed the budget.
        assert!(
            host.output_read_buffer_with_budget(&mut assets, b"a", &file.name, 0, 0, before - 1)
                .is_err()
        );
        assert_eq!(host.output.as_ref().unwrap().live_decoder_count(), 0);
        assert!(
            host.output_read_buffer_with_budget(&mut assets, b"a", &file.name, 0, 0, before)
                .unwrap()
        );
        // A second buffer over the budget takes the place of the first.
        assert!(
            host.output_read_buffer_with_budget(&mut assets, b"b", &file.name, 0, 0, before)
                .unwrap()
        );
        let live = |host: &SoundHost| {
            let output = host.output.as_ref().unwrap();
            let ids: Vec<_> = output.decoders.keys().cloned().collect();
            (ids, output.live_decoder_resident())
        };
        assert_eq!(live(&host), (vec![b"b".to_vec()], before));
        // Two buffers of one file hold its bytes once, and need the file
        // itself only once.
        std::fs::remove_file(dir.0.join("tone.wav")).unwrap();
        let encoded = host.output.as_ref().unwrap().decoders[&b"b"[..]]
            .decoder
            .as_ref()
            .unwrap()
            .encoded()
            .len();
        let both = 2 * before - encoded;
        assert!(
            host.output_read_buffer_with_budget(&mut assets, b"a", &file.name, 0, 0, both)
                .unwrap()
        );
        assert_eq!(live(&host), (vec![b"a".to_vec(), b"b".to_vec()], both));
        assert!(
            host.output_read_buffer_with_budget(&mut assets, b"b", &file.name, 0, 0, both - 1)
                .unwrap()
        );
        assert_eq!(live(&host), (vec![b"b".to_vec()], before));

        dir.loose("small.ogg", super::super::tests::OGG);
        host.live_output().unwrap();
        let initial = host
            .read_decoder(
                &mut assets,
                b"small.ogg".to_vec(),
                super::super::MAX_AUDIO_BYTES,
            )
            .unwrap()
            .resident_bytes();
        assert!(
            host.output_read_buffer_with_budget(&mut assets, b"ogg", b"small.ogg", 0, 0, initial)
                .unwrap()
        );
        assert_eq!(
            host.output.as_ref().unwrap().live_decoder_resident(),
            initial
        );
        let error = host
            .output_read_buffer_with_budget(&mut assets, b"ogg", b"small.ogg", 0, 2, initial)
            .unwrap_err();
        assert_eq!(error.to_string(), "live decoder allocation limit");
        assert_eq!(host.output.as_ref().unwrap().live_decoder_count(), 0);
    }

    #[test]
    fn live_prefill_budget_and_damaged_stream_discard_prefix_without_overwriting_ring() {
        let (dir, mut host, mut assets, file) = fixture();
        host.live_output().unwrap();
        host.output.as_mut().unwrap().prepared_bytes = 64 * 1024 * 1024 - 2;
        assert!(
            host.output_read_buffer(&mut assets, b"x", &file.name, 0, 2)
                .unwrap()
        );
        assert_eq!(
            host.output.as_ref().unwrap().prepared_bytes,
            64 * 1024 * 1024
        );
        assert!(
            host.output_read_buffer(&mut assets, b"x", &file.name, 0, 1)
                .is_err()
        );
        assert!(
            host.output_read_buffer(&mut assets, b"x", &file.name, 0, u64::MAX)
                .is_err()
        );

        host.output.as_mut().unwrap().prepared_bytes = 2;
        host.output(SoundOutput::Buffer {
            id: b"x",
            operation: SoundBuffer::Create {
                file: &file,
                bytes: 4,
                private_wave: false,
            },
        })
        .unwrap();
        host.output(SoundOutput::Buffer {
            id: b"x",
            operation: SoundBuffer::Write {
                offset: 0,
                source: Some(0),
                bytes: 2,
            },
        })
        .unwrap();
        assert!(
            host.output_read_buffer(&mut assets, b"x", &file.name, 0, 2)
                .unwrap()
        );
        let mut broken = super::super::tests::OGG.to_vec();
        let starts: Vec<usize> = broken
            .windows(4)
            .enumerate()
            .filter_map(|(at, bytes)| (bytes == b"OggS").then_some(at))
            .collect();
        let [.., header, audio] = starts[..] else {
            unreachable!()
        };
        broken.splice(
            audio..audio,
            super::super::tests::OGG[header..audio].iter().copied(),
        );
        dir.loose("broken.ogg", &broken);
        assert!(
            !host
                .output_read_buffer(&mut assets, b"bad", b"broken.ogg", 0, 2)
                .unwrap()
        );
        let output = host.output.as_ref().unwrap();
        assert_eq!(output.prepared_bytes, 0);
        assert!(output.prepared.is_empty());
        assert!(
            host.output(SoundOutput::Buffer {
                id: b"x",
                operation: SoundBuffer::Write {
                    offset: 2,
                    source: Some(0),
                    bytes: 2
                }
            })
            .is_err()
        );
        played(&mut host, b"x", 1);
        let pcm = host.take_live_pcm();
        assert_eq!(i16::from_le_bytes([pcm[0], pcm[1]]), 0x1235);
        assert_eq!(
            host.output_read_buffer(&mut assets, b"missing", b"missing.wav", 0, 2)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        host.output = None;
        assert!(
            host.output_read_buffer(&mut assets, b"none", b"missing.wav", 0, 2)
                .unwrap()
        );
    }

    #[test]
    fn write_checks_the_created_buffer_and_each_prepared_interval_key() {
        for mismatch in 0..3 {
            let (_dir, mut host, mut assets, mut file) = fixture();
            assert!(
                host.output(SoundOutput::Buffer {
                    id: b"missing",
                    operation: SoundBuffer::Write {
                        offset: 0,
                        source: None,
                        bytes: 2,
                    }
                })
                .is_err()
            );
            assert!(host.output_read(&mut assets, &file.name, 0, 2).unwrap());
            if mismatch == 0 {
                file.name = b"other.wav".to_vec();
            }
            host.output(SoundOutput::Buffer {
                id: b"x",
                operation: SoundBuffer::Create {
                    file: &file,
                    bytes: 4,
                    private_wave: false,
                },
            })
            .unwrap();
            let error = host
                .output(SoundOutput::Buffer {
                    id: b"x",
                    operation: SoundBuffer::Write {
                        offset: 0,
                        source: Some(u64::from(mismatch == 1)),
                        bytes: if mismatch == 2 { 1 } else { 2 },
                    },
                })
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                "sound prefill and write intervals differ"
            );
        }
    }

    #[test]
    fn export_checks_real_riff_duration_before_moving_the_mixer_clock() {
        let (_dir, mut host, _assets, _file) = fixture();
        host.output(SoundOutput::Interval {
            audio_ms: 24347886,
            game_ms: 24347886,
        })
        .unwrap();
        for game_ms in [-1, 24347887, i64::MAX] {
            let error = host
                .output(SoundOutput::Interval {
                    audio_ms: 24347887,
                    game_ms,
                })
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                "sound export exceeds the RIFF duration limit"
            );
        }
    }

    #[test]
    fn disposal_and_native_release_reclaim_only_their_owned_buffer_and_source() {
        let (_dir, mut host, _assets, file) = fixture();
        for id in [b"a".as_slice(), b"b"] {
            host.output(SoundOutput::Buffer {
                id,
                operation: SoundBuffer::Create {
                    file: &file,
                    bytes: 4,
                    private_wave: false,
                },
            })
            .unwrap();
        }
        host.dispose_output(b"a");
        assert_eq!(host.cursor(b"a"), None);
        assert!(host.cursor(b"b").is_some());
        let sources = &host.output.as_ref().unwrap().sources;
        assert_eq!(sources.len(), 1);
        assert!(sources.contains_key(b"b".as_slice()));
        host.output(SoundOutput::Buffer {
            id: b"b",
            operation: SoundBuffer::Release,
        })
        .unwrap();
        assert_eq!(host.cursor(b"b"), None);
        assert!(host.output.as_ref().unwrap().sources.is_empty());
    }

    #[test]
    fn a_live_buffer_gives_its_decoder_back_and_follows_its_file() {
        let (dir, mut host, mut assets, file) = fixture();
        host.live_output().unwrap();
        dir.loose("other.wav", &wave(1, 16, 1000, &[9, 8, 7, 6]));
        let other = loaded(host.asset(&mut assets, b"other.wav").unwrap());
        let prepared = |host: &mut SoundHost, assets: &mut Assets, file: &SoundFile| {
            assert!(
                host.output_read_buffer(assets, b"a", &file.name, 0, 2)
                    .unwrap()
            );
            let output = host.output.as_mut().unwrap();
            output.prepared_bytes = 0;
            output.prepared.pop_front().unwrap().bytes
        };
        let buffer = |host: &mut SoundHost, operation| {
            host.output(SoundOutput::Buffer {
                id: b"a",
                operation,
            })
            .unwrap();
            host.output.as_ref().unwrap().live_decoder_count()
        };
        let first = prepared(&mut host, &mut assets, &file);
        // Even a read that comes before the buffer is replaced.
        assert_eq!(prepared(&mut host, &mut assets, &other), [9, 8]);
        assert_eq!(prepared(&mut host, &mut assets, &file), first);
        let create = SoundBuffer::Create {
            file: &other,
            bytes: 4,
            private_wave: false,
        };
        assert_eq!(buffer(&mut host, create), 0);
        prepared(&mut host, &mut assets, &other);
        assert_eq!(buffer(&mut host, SoundBuffer::Release), 0);
        prepared(&mut host, &mut assets, &other);
        host.dispose_output(b"a");
        assert_eq!(host.output.as_ref().unwrap().live_decoder_count(), 0);
        assert_eq!(LIVE_DECODER_BUDGET, 0x2000_0000);
    }

    #[test]
    fn a_window_may_play_longer_than_a_wave_file_can_be() {
        let (_dir, mut host, _assets, _file) = fixture();
        let late = SoundOutput::Interval {
            audio_ms: 0,
            game_ms: 40_000_000,
        };
        assert!(host.output(late).is_err());
        host.live_output().unwrap();
        let late = SoundOutput::Interval {
            audio_ms: 0,
            game_ms: 40_000_000,
        };
        host.output(late).unwrap();
    }

    #[test]
    fn eight_bit_source_padding_and_private_sixteen_bit_silence_keep_raw_values() {
        let (dir, mut host, mut assets, private_file) = fixture();
        dir.loose("eight.wav", &wave(1, 8, 1000, &[0, 128, 255]));
        let file = loaded(host.asset(&mut assets, b"eight.wav").unwrap());
        host.output(SoundOutput::Buffer {
            id: b"x",
            operation: SoundBuffer::Create {
                file: &file,
                bytes: 4,
                private_wave: false,
            },
        })
        .unwrap();
        assert!(host.output_read(&mut assets, &file.name, 0, 3).unwrap());
        for operation in [
            SoundBuffer::Write {
                offset: 0,
                source: Some(0),
                bytes: 3,
            },
            SoundBuffer::Write {
                offset: 3,
                source: None,
                bytes: 1,
            },
            SoundBuffer::Frequency(44100),
            SoundBuffer::Play {
                reserved: 0,
                priority: 0,
                flags: 1,
            },
        ] {
            host.output(SoundOutput::Buffer {
                id: b"x",
                operation,
            })
            .unwrap();
        }
        host.output(SoundOutput::Interval {
            audio_ms: 1,
            game_ms: 1,
        })
        .unwrap();
        host.output(SoundOutput::Advance { audio_ms: 1 }).unwrap();
        host.output(SoundOutput::Buffer {
            id: b"x",
            operation: SoundBuffer::Release,
        })
        .unwrap();
        host.output(SoundOutput::Buffer {
            id: b"private",
            operation: SoundBuffer::Create {
                file: &private_file,
                bytes: 4,
                private_wave: true,
            },
        })
        .unwrap();
        for operation in [
            SoundBuffer::Write {
                offset: 0,
                source: Some(0),
                bytes: 4,
            },
            SoundBuffer::Play {
                reserved: 0,
                priority: 0,
                flags: 1,
            },
        ] {
            host.output(SoundOutput::Buffer {
                id: b"private",
                operation,
            })
            .unwrap();
        }
        host.output(SoundOutput::Interval {
            audio_ms: 2,
            game_ms: 2,
        })
        .unwrap();
        host.output(SoundOutput::Advance { audio_ms: 2 }).unwrap();
        host.finish_output().unwrap().unwrap().keep().unwrap();
        let wave = std::fs::read(dir.0.join("out.wav")).unwrap();
        assert_eq!(wave.len(), 44 + 89 * 4);
        for (index, frame) in wave[44..44 + 45 * 4].as_chunks::<4>().0.iter().enumerate() {
            let expected = [-32768i16, 0, 32512, -32768][index % 4];
            assert_eq!(i16::from_le_bytes([frame[0], frame[1]]), expected);
            assert_eq!(i16::from_le_bytes([frame[2], frame[3]]), expected);
        }
        assert!(wave[44 + 45 * 4..].iter().all(|&byte| byte == 0));
    }

    fn played(host: &mut SoundHost, id: &[u8], ms: i64) {
        let play = SoundBuffer::Play {
            reserved: 0,
            priority: 0,
            flags: 1,
        };
        for operation in [SoundBuffer::Frequency(44100), play] {
            host.output(SoundOutput::Buffer { id, operation }).unwrap();
        }
        let interval = SoundOutput::Interval {
            audio_ms: ms,
            game_ms: ms,
        };
        for event in [interval, SoundOutput::Advance { audio_ms: ms }] {
            host.output(event).unwrap();
        }
    }

    fn frames(dir: &Scratch, host: &mut SoundHost) -> Vec<[i16; 2]> {
        host.finish_output().unwrap().unwrap().keep().unwrap();
        let wave = std::fs::read(dir.0.join("out.wav")).unwrap();
        wave[44..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[a, b, c, d]| [i16::from_le_bytes([a, b]), i16::from_le_bytes([c, d])])
            .collect()
    }

    #[test]
    fn padding_fills_its_whole_interval_and_a_private_8_bit_wave_is_silent() {
        for (private, source, expected) in [(false, None, -32768), (true, Some(0), 0)] {
            let (dir, mut host, _assets, mut file) = fixture();
            file.bits_per_sample = 8;
            for operation in [
                SoundBuffer::Create {
                    file: &file,
                    bytes: 20_000,
                    private_wave: private,
                },
                SoundBuffer::Write {
                    offset: 0,
                    source,
                    bytes: 20_000,
                },
            ] {
                host.output(SoundOutput::Buffer {
                    id: b"x",
                    operation,
                })
                .unwrap();
            }
            played(&mut host, b"x", 500);
            let frames = frames(&dir, &mut host);
            assert_eq!(frames.len(), 22050);
            assert!(frames.iter().all(|&frame| frame == [expected; 2]));
        }
    }

    #[test]
    fn written_bytes_return_to_the_budget_and_pan_reaches_the_mixer() {
        for (pan, expected) in [(-10000, [1001, 0]), (10000, [0, 1001]), (0, [1001, 1001])] {
            let (dir, mut host, mut assets, _file) = fixture();
            dir.loose("flat.wav", &wave(1, 16, 44100, &1001i16.to_le_bytes()));
            let file = loaded(host.asset(&mut assets, b"flat.wav").unwrap());
            host.output(SoundOutput::Buffer {
                id: b"x",
                operation: SoundBuffer::Create {
                    file: &file,
                    bytes: 2,
                    private_wave: false,
                },
            })
            .unwrap();
            for _ in 0..2 {
                assert!(host.output_read(&mut assets, &file.name, 0, 2).unwrap());
                assert_eq!(host.output.as_ref().unwrap().prepared_bytes, 2);
                host.output(SoundOutput::Buffer {
                    id: b"x",
                    operation: SoundBuffer::Write {
                        offset: 0,
                        source: Some(0),
                        bytes: 2,
                    },
                })
                .unwrap();
                assert_eq!(host.output.as_ref().unwrap().prepared_bytes, 0);
            }
            host.output(SoundOutput::Buffer {
                id: b"x",
                operation: SoundBuffer::Pan(pan),
            })
            .unwrap();
            played(&mut host, b"x", 10);
            let frames = frames(&dir, &mut host);
            assert_eq!(frames.len(), 441);
            assert!(frames.iter().all(|&frame| frame == expected), "{pan}");
        }
    }

    #[test]
    fn unaligned_reads_do_not_pass_the_frames_they_need() {
        let dir = Scratch::new();
        let bytes: Vec<u8> = (0..120).collect();
        dir.loose("tone.wav", &wave(2, 16, 1000, &bytes));
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        assert!(host.output_read(&mut assets, b"tone.wav", 0, 4).unwrap());
        let decoded = host.decode(&mut assets, b"tone.wav").unwrap();
        for from in 0..20_usize {
            for length in 1..20 {
                let mut raw = vec![0; length];
                decoded.read_raw(from as u64, &mut raw).unwrap();
                assert_eq!(raw, bytes[from..from + length]);
                let next = (from + length).div_ceil(4) as u64;
                assert_eq!(decoded.decoder.as_ref().unwrap().position(), next);
            }
        }
        // A cached frame survives reads elsewhere.
        assert_eq!(decoded.sample(2, 1), Some(0x0b0a));
        decoded.read_raw(60, &mut [0; 8]).unwrap();
        assert_eq!(decoded.sample(2, 0), Some(0x0908));
        assert_eq!(decoded.sample(3, 0), Some(0x0d0c));
    }

    #[test]
    fn wide_rings_hold_the_high_bytes_of_the_decoded_samples() {
        for bits in [24_u16, 32] {
            let (dir, mut host, mut assets, _file) = fixture();
            let width = usize::from(bits / 8);
            // Two frames of 0x1235 and -0x1268 with low bytes that are lost.
            let mut bytes = vec![0x55; width * 2];
            bytes[width - 2..width].copy_from_slice(&[0x35, 0x12]);
            bytes[width * 2 - 2..].copy_from_slice(&[0x98, 0xed]);
            dir.loose("wide.wav", &wave(1, bits, 44100, &bytes));
            let file = loaded(host.asset(&mut assets, b"wide.wav").unwrap());
            let length = bytes.len() as u64;
            host.output(SoundOutput::Buffer {
                id: b"x",
                operation: SoundBuffer::Create {
                    file: &file,
                    bytes: length,
                    private_wave: false,
                },
            })
            .unwrap();
            // The two reads meet inside the first sample.
            for (from, to) in [(0, 2), (2, length)] {
                assert!(
                    host.output_read(&mut assets, &file.name, from, to - from)
                        .unwrap()
                );
                host.output(SoundOutput::Buffer {
                    id: b"x",
                    operation: SoundBuffer::Write {
                        offset: from,
                        source: Some(from),
                        bytes: to - from,
                    },
                })
                .unwrap();
            }
            assert_eq!(host.output.as_ref().unwrap().prepared_bytes, 0);
            host.output(SoundOutput::Buffer {
                id: b"x",
                operation: SoundBuffer::Play {
                    reserved: 0,
                    priority: 0,
                    flags: 1,
                },
            })
            .unwrap();
            for event in [
                SoundOutput::Interval {
                    audio_ms: 1,
                    game_ms: 1,
                },
                SoundOutput::Advance { audio_ms: 1 },
            ] {
                host.output(event).unwrap();
            }
            host.finish_output().unwrap().unwrap().keep().unwrap();
            let wave = std::fs::read(dir.0.join("out.wav")).unwrap();
            for (index, frame) in wave[44..].as_chunks::<4>().0.iter().enumerate() {
                let expected = [0x1235_i16, -0x1268][index % 2].to_le_bytes();
                assert_eq!(frame[..2], expected, "{bits} {index}");
                assert_eq!(frame[2..], expected, "{bits} {index}");
            }
        }
    }
}
