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
}

impl MovieDecoder {
    /// Read formats and initial presentation times. With no system header,
    /// proving that a second stream is absent can require reaching EOF.
    pub fn open<V: MovieInput + 'static, A: MovieInput + 'static>(
        video: V,
        audio: A,
    ) -> io::Result<Self> {
        Self::probe(Box::new(video), Box::new(audio), false)
    }

    /// Text-mode preparation: discover streams and measure their end times
    /// in one bounded pass. Damaged units are recorded and skipped.
    pub fn open_with_duration<V: MovieInput + 'static, A: MovieInput + 'static>(
        video: V,
        audio: A,
    ) -> io::Result<Self> {
        Self::probe(Box::new(video), Box::new(audio), true)
    }

    fn probe(mut video: Input, mut audio: Input, full: bool) -> io::Result<Self> {
        video.rewind()?;
        audio.rewind()?;
        let mut prefix = [0; 4];
        video.read_exact(&mut prefix)?;
        video.rewind()?;
        let diagnostics = Diagnostics::default();
        if prefix == [0x30, 0x26, 0xb2, 0x75] {
            #[cfg(windows)]
            {
                let (backend, metadata) = super::windows::AsfMovie::open(video, audio, full)?;
                return Ok(Self {
                    metadata,
                    diagnostics,
                    backend: Backend::Asf(Box::new(backend)),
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
        let (metadata, video_id, audio_id) = scan(&mut video, full, diagnostics.clone())?;
        video.rewind()?;
        let mut video = Box::new(MpegVideo::from_program_stream(video, video_id.unwrap_or(0)));
        let mut audio = Box::new(Mp2Audio::from_program_stream(audio, audio_id.unwrap_or(0)));
        video.diagnostics(diagnostics.clone());
        audio.diagnostics(diagnostics.clone());
        Ok(Self {
            metadata,
            diagnostics,
            backend: Backend::Mpeg { video, audio },
        })
    }

    pub fn metadata(&self) -> &MovieMetadata {
        &self.metadata
    }
    pub fn diagnostics(&self) -> MovieDiagnostics {
        self.diagnostics.snapshot()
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
                self.metadata = result?.0;
                Ok(())
            }
        }
    }

    pub fn next_video(&mut self) -> Result<Option<Arc<VideoFrame>>, DecodeError> {
        if self.metadata.video.is_none() {
            return Ok(None);
        }
        match &mut self.backend {
            #[cfg(windows)]
            Backend::Asf(movie) => movie.next_video(),
            Backend::Mpeg { video, .. } => video.next_frame(),
        }
    }
    pub fn next_audio(&mut self) -> Result<Option<AudioBlock>, DecodeError> {
        if self.metadata.audio.is_none() {
            return Ok(None);
        }
        match &mut self.backend {
            #[cfg(windows)]
            Backend::Asf(movie) => movie.next_audio(),
            Backend::Mpeg { audio, .. } => audio.next_block(),
        }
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
) -> io::Result<(MovieMetadata, Option<u8>, Option<u8>)> {
    // Only one demuxer touches the file. Two parsers receive at most one
    // queued PES each; they share the decoding syntax, clocks and recovery.
    let video_done = AtomicBool::new(false);
    let audio_done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let (vtx, vrx) = mpsc::sync_channel(1);
        let (atx, arx) = mpsc::sync_channel(1);
        let vd = diagnostics.clone();
        let ad = diagnostics.clone();
        let vdone = &video_done;
        let adone = &audio_done;
        let video = scope.spawn(move || {
            let input = PacketReader::from_packets(vrx, PacketKind::Video(0), vd.clone());
            let result = MpegVideo::from_packets(input, vd).scan_headers(full);
            vdone.store(true, Ordering::Release);
            result
        });
        let audio = scope.spawn(move || {
            let input = PacketReader::from_packets(arx, PacketKind::Audio(0), ad.clone());
            let result = Mp2Audio::from_packets(input, ad).scan_headers(full);
            adone.store(true, Ordering::Release);
            result
        });
        let mut stream = ProgramStream::new(source);
        stream.diagnostics = diagnostics.clone();
        let (mut video_id, mut audio_id) = (None, None);
        let result = loop {
            match stream.next_packet() {
                Ok(Some(packet)) => match packet.kind {
                    PacketKind::Video(id) if id == *video_id.get_or_insert(id) => {
                        let _ = vtx.send(packet);
                    }
                    PacketKind::Audio(id) if id == *audio_id.get_or_insert(id) => {
                        let _ = atx.send(packet);
                    }
                    _ => {}
                },
                Ok(None) => break Ok(()),
                Err(_) if stream.failure_class() == FailureClass::Recoverable => continue,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof && !stream.input_failed() => {
                    break Ok(());
                }
                Err(e) => break Err(e),
            }
            if !full
                && (video_done.load(Ordering::Acquire)
                    || stream.bounds.is_some_and(|(_, video)| video == 0))
                && (audio_done.load(Ordering::Acquire)
                    || stream.bounds.is_some_and(|(audio, _)| audio == 0))
            {
                break Ok(());
            }
        };
        drop(vtx);
        drop(atx);
        let v = video
            .join()
            .map_err(|_| io::Error::other("video header worker panicked"))?;
        let a = audio
            .join()
            .map_err(|_| io::Error::other("audio header worker panicked"))?;
        result?;
        if let Err(error) = &v {
            if error.kind() == io::ErrorKind::Unsupported {
                return Err(io::Error::new(error.kind(), error.to_string()));
            }
            diagnostics.unavailable(true, &error.to_string());
        }
        if let Err(error) = &a {
            diagnostics.unavailable(false, &error.to_string());
        }
        let unsupported = a
            .as_ref()
            .err()
            .filter(|e| e.kind() == io::ErrorKind::Unsupported)
            .map(|e| e.to_string());
        let v = v.ok().flatten();
        let a = a.ok().flatten();
        if v.is_none() {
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
        if a.is_none() {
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
        Ok((
            MovieMetadata {
                video: v.map(|v| v.format),
                audio: a.map(|a| a.format),
                start,
                duration: if full {
                    Some(end.checked_sub(start)?)
                } else {
                    None
                },
            },
            video_id,
            audio_id,
        ))
    })
}
