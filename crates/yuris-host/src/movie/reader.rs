use std::io::{self, Read, Seek};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

use super::{
    AudioBlock, DecodeError, ElementaryStream, FailureClass, MovieDiagnostics, MovieMetadata,
    Mp2Audio, MpegVideo, PacketKind, ProgramStream, VideoFrame, bits::invalid,
    diagnostics::Diagnostics, elementary::PacketReader,
};

pub trait MovieInput: Read + Seek + Send {}
impl<T: Read + Seek + Send> MovieInput for T {}
pub(super) type Input = Box<dyn MovieInput>;

struct Probe {
    metadata: MovieMetadata,
    ids: [Option<u8>; 2],
    pending: [bool; 2],
}

enum Backend {
    #[cfg(windows)]
    Asf(Box<super::windows::AsfMovie>),
    Mpeg {
        video: Box<MpegVideo<ElementaryStream<Input>>>,
        audio: Box<Mp2Audio<ElementaryStream<Input>>>,
    },
}

/// Decode-only reader. Construct, use and drop it on its decoding worker.
/// Inputs must address identical immutable bytes with independent cursors
/// (File::try_clone does not guarantee this). No duration scan is needed for
/// playback. Elementary traversals discard other tracks, with bounded memory.
pub struct MovieDecoder {
    metadata: MovieMetadata,
    diagnostics: Diagnostics,
    backend: Backend,
    pending: [bool; 2],
}

impl MovieDecoder {
    /// Read initial formats/times. After a usable track is found, limit
    /// discovery to 1 MiB and leave very late/unknown tracks pending.
    pub fn open<V: MovieInput + 'static, A: MovieInput + 'static>(
        video: V,
        audio: A,
    ) -> io::Result<Self> {
        Self::probe(Box::new(video), Box::new(audio), false, None)
    }

    /// Playback admission includes decoder work and all presentation slots.
    /// Format changes are checked before their first output allocation too.
    pub fn open_for_playback<V: MovieInput + 'static, A: MovieInput + 'static>(
        video: V,
        audio: A,
        target: (u32, u32),
    ) -> io::Result<Self> {
        Self::probe(Box::new(video), Box::new(audio), false, Some(target))
    }

    /// Text-mode preparation: discover streams and measure their end times
    /// in one bounded pass. Damaged units are recorded and skipped.
    pub fn open_with_duration<V: MovieInput + 'static, A: MovieInput + 'static>(
        video: V,
        audio: A,
    ) -> io::Result<Self> {
        Self::probe(Box::new(video), Box::new(audio), true, None)
    }

    fn probe(
        mut video: Input,
        mut audio: Input,
        full: bool,
        target: Option<(u32, u32)>,
    ) -> io::Result<Self> {
        video.rewind()?;
        audio.rewind()?;
        let mut prefix = [0; 4];
        video.read_exact(&mut prefix)?;
        video.rewind()?;
        let diagnostics = Diagnostics::default();
        if prefix == [0x30, 0x26, 0xb2, 0x75] {
            #[cfg(windows)]
            {
                let (backend, metadata) =
                    super::windows::AsfMovie::open(video, audio, full, target)?;
                return Ok(Self {
                    metadata,
                    diagnostics,
                    backend: Backend::Asf(Box::new(backend)),
                    pending: [false; 2],
                });
            }
            #[cfg(not(windows))]
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "ASF decoding requires system Media Foundation codecs",
            ));
        }
        if prefix[..3] != [0, 0, 1] {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported movie container",
            ));
        }
        let probe = scan(&mut video, full, diagnostics.clone())?;
        if let (Some(target), Some(format)) = (target, &probe.metadata.video) {
            super::PlaybackStorage::new((format.width, format.height), target)?;
        }
        let [video_id, audio_id] = probe.ids;
        video.rewind()?;
        let mut video = Box::new(match video_id {
            Some(id) => MpegVideo::from_program_stream(video, id),
            None => MpegVideo::first_stream(video),
        });
        let mut audio = Box::new(match audio_id {
            Some(id) => Mp2Audio::from_program_stream(audio, id),
            None => Mp2Audio::first_stream(audio),
        });
        video.diagnostics(diagnostics.clone());
        video.playback_target = target;
        audio.diagnostics(diagnostics.clone());
        Ok(Self {
            metadata: probe.metadata,
            diagnostics,
            backend: Backend::Mpeg { video, audio },
            pending: probe.pending,
        })
    }

    pub fn metadata(&self) -> &MovieMetadata {
        &self.metadata
    }
    pub fn diagnostics(&self) -> MovieDiagnostics {
        self.diagnostics.snapshot()
    }
    /// Video/audio discovery flags. None format plus true means unknown,
    /// rather than absent. next_video/next_audio complete that discovery.
    pub fn pending_streams(&self) -> [bool; 2] {
        self.pending
    }

    /// Measure on a worker before playback, or on a separate reader while
    /// playing. This operation resets both decoding cursors to the beginning.
    pub fn scan_duration(&mut self) -> io::Result<()> {
        match &mut self.backend {
            #[cfg(windows)]
            Backend::Asf(movie) => {
                let duration = movie.scan_duration(self.metadata.start);
                self.rewind()?;
                self.metadata.duration = duration?;
                Ok(())
            }
            Backend::Mpeg { video, .. } => {
                video.rewind()?;
                let source = video.source_mut();
                source.rewind()?;
                let result = scan(source, true, self.diagnostics.clone());
                self.rewind()?;
                self.metadata = result?.metadata;
                self.pending = [false; 2];
                Ok(())
            }
        }
    }

    pub fn next_video(&mut self) -> Result<Option<Arc<VideoFrame>>, DecodeError> {
        if self.metadata.video.is_none() && !self.pending[0] {
            return Ok(None);
        }
        let result = match &mut self.backend {
            #[cfg(windows)]
            Backend::Asf(movie) => movie.next_video(),
            Backend::Mpeg { video, .. } => video.next_frame(),
        };
        if self.pending[0] {
            match &result {
                Ok(Some(frame)) => {
                    self.metadata.video = Some(frame.format.clone());
                    self.metadata.start = self.metadata.start.min(frame.timing.pts);
                    self.pending[0] = false;
                }
                Ok(None) => {
                    self.pending[0] = false;
                    self.diagnostics
                        .unavailable(true, "no usable video access unit");
                }
                Err(e) if e.class == FailureClass::Fatal => {
                    self.pending[0] = false;
                    self.diagnostics.unavailable(true, &e.to_string());
                }
                _ => {}
            }
        }
        result
    }
    pub fn next_audio(&mut self) -> Result<Option<AudioBlock>, DecodeError> {
        if self.metadata.audio.is_none() && !self.pending[1] {
            return Ok(None);
        }
        let result = match &mut self.backend {
            #[cfg(windows)]
            Backend::Asf(movie) => movie.next_audio(),
            Backend::Mpeg { audio, .. } => audio.next_block(),
        };
        if self.pending[1] {
            match &result {
                Ok(Some(block)) => {
                    self.metadata.audio = Some(super::AudioFormat {
                        sample_rate: block.sample_rate,
                        channels: block.channels,
                    });
                    self.metadata.start = self.metadata.start.min(block.timing.pts);
                    self.pending[1] = false;
                }
                Ok(None) => {
                    self.pending[1] = false;
                    self.diagnostics
                        .unavailable(false, "no usable audio access unit");
                }
                Err(e) if e.class == FailureClass::Fatal => {
                    self.pending[1] = false;
                    self.diagnostics.unavailable(false, &e.to_string());
                }
                _ => {}
            }
        }
        result
    }
    pub fn rewind(&mut self) -> io::Result<()> {
        match &mut self.backend {
            #[cfg(windows)]
            Backend::Asf(movie) => movie.rewind(),
            Backend::Mpeg { video, audio } => {
                video.rewind()?;
                audio.rewind()
            }
        }
    }
}

fn scan<R: Read + Seek + Send>(
    source: R,
    full: bool,
    diagnostics: Diagnostics,
) -> io::Result<Probe> {
    // Only one demuxer touches the file. Two parsers receive at most one
    // queued PES each; they share the decoding syntax, clocks and recovery.
    let video_done = AtomicBool::new(false);
    let audio_done = AtomicBool::new(false);
    let ready = Arc::new(AtomicBool::new(false));
    std::thread::scope(|scope| {
        let (vtx, vrx) = mpsc::sync_channel(1);
        let (atx, arx) = mpsc::sync_channel(1);
        let (vprogress, vrequests) = mpsc::channel();
        let (aprogress, arequests) = mpsc::channel();
        let vd = diagnostics.clone();
        let ad = diagnostics.clone();
        let vdone = &video_done;
        let adone = &audio_done;
        let vready = ready.clone();
        let aready = ready.clone();
        let video = scope.spawn(move || {
            let mut input = PacketReader::from_packets(vrx, PacketKind::Video(0), vd.clone());
            if !full {
                input.notify_packet_requests(vprogress.clone());
            }
            let result = MpegVideo::from_packets(input, vd).scan_headers(full);
            if result.as_ref().is_ok_and(|info| info.is_some()) {
                vready.store(true, Ordering::Release);
            }
            vdone.store(true, Ordering::Release);
            let _ = vprogress.send(());
            result
        });
        let audio = scope.spawn(move || {
            let mut input = PacketReader::from_packets(arx, PacketKind::Audio(0), ad.clone());
            if !full {
                input.notify_packet_requests(aprogress.clone());
            }
            let result = Mp2Audio::from_packets(input, ad).scan_headers(full);
            if result.as_ref().is_ok_and(|info| info.is_some()) {
                aready.store(true, Ordering::Release);
            }
            adone.store(true, Ordering::Release);
            let _ = aprogress.send(());
            result
        });
        if !full {
            // Each parser either needs its next packet or has finished. Wait
            // for that acknowledgement before reading ahead: scheduling must
            // not delay publishing a usable track past the probe byte budget.
            let _ = vrequests.recv();
            let _ = arequests.recv();
        }
        let ready_seen = ready.clone();
        let mut stream = ProgramStream::new(source);
        stream.diagnostics = diagnostics.clone();
        if !full {
            stream.probe_limit = Some((1024 * 1024, ready));
        }
        let (mut video_id, mut audio_id) = (None, None);
        let result = loop {
            match stream.next_packet() {
                Ok(Some(packet)) => {
                    let requests = match packet.kind {
                        PacketKind::Video(id) if id == *video_id.get_or_insert(id) => {
                            vtx.send(packet).is_ok().then_some(&vrequests)
                        }
                        PacketKind::Audio(id) if id == *audio_id.get_or_insert(id) => {
                            atx.send(packet).is_ok().then_some(&arequests)
                        }
                        _ => None,
                    };
                    if !full && let Some(requests) = requests {
                        let _ = requests.recv();
                    }
                }
                Ok(None) => break Ok(()),
                Err(_) if stream.failure_class() == FailureClass::Recoverable => continue,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof && !stream.input_failed() => {
                    break Ok(());
                }
                Err(e) => break Err(e),
            }
            if stream.input_failed() {
                continue;
            }
            if !full
                && (video_done.load(Ordering::Acquire)
                    || stream.bounds.is_some_and(|(_, video)| video == 0))
                && (audio_done.load(Ordering::Acquire)
                    || stream.bounds.is_some_and(|(audio, _)| audio == 0))
                && ready_seen.load(Ordering::Acquire)
            {
                // A zero bound only ends the search. A later system header
                // can still list the stream, so it stays pending.
                stream.probe_stopped = true;
                break Ok(());
            }
        };
        diagnostics.probing_stop(stream.probe_stopped);
        drop(vtx);
        drop(atx);
        let v = video
            .join()
            .map_err(|_| io::Error::other("video header worker panicked"))?;
        let a = audio
            .join()
            .map_err(|_| io::Error::other("audio header worker panicked"))?;
        diagnostics.probing_stop(false);
        result?;
        let pending = [
            stream.probe_stopped && !v.as_ref().is_ok_and(|info| info.is_some()),
            stream.probe_stopped
                && !a.as_ref().is_ok_and(|info| info.is_some())
                && !a
                    .as_ref()
                    .err()
                    .is_some_and(|e| e.kind() == io::ErrorKind::Unsupported),
        ];
        if let Err(error) = &v {
            if error.kind() == io::ErrorKind::Unsupported {
                return Err(io::Error::new(error.kind(), error.to_string()));
            }
            if !pending[0] {
                diagnostics.unavailable(true, &error.to_string());
            }
        }
        if let Err(error) = &a
            && !pending[1]
        {
            diagnostics.unavailable(false, &error.to_string());
        }
        let unsupported = a
            .as_ref()
            .err()
            .filter(|e| e.kind() == io::ErrorKind::Unsupported)
            .map(|e| e.to_string());
        let v = v.ok().flatten();
        let a = a.ok().flatten();
        if v.is_none() && !pending[0] {
            diagnostics.unavailable(true, "no usable video access unit");
            if video_id.is_some() {
                diagnostics.record(
                    super::MovieStream::Video,
                    0,
                    FailureClass::Recoverable,
                    "no usable video access unit",
                );
            }
        }
        if a.is_none() && !pending[1] {
            diagnostics.unavailable(false, "no usable audio access unit");
            if audio_id.is_some() {
                diagnostics.record(
                    super::MovieStream::Audio,
                    0,
                    FailureClass::Recoverable,
                    "no usable audio access unit",
                );
            }
        }
        if v.is_none()
            && a.is_none()
            && let Some(reason) = unsupported
        {
            return Err(io::Error::new(io::ErrorKind::Unsupported, reason));
        }
        let start = v
            .as_ref()
            .map(|v| v.start)
            .into_iter()
            .chain(a.as_ref().map(|a| a.start))
            .min()
            .ok_or_else(|| invalid("movie contains no usable access units"))?;
        let end = v
            .as_ref()
            .map(|v| v.end)
            .into_iter()
            .chain(a.as_ref().map(|a| a.end))
            .max()
            .unwrap();
        Ok(Probe {
            metadata: MovieMetadata {
                video: v.map(|v| v.format),
                audio: a.map(|a| a.format),
                start,
                duration: if full {
                    Some(end.checked_sub(start)?)
                } else {
                    None
                },
            },
            ids: [video_id, audio_id],
            pending,
        })
    })
}
