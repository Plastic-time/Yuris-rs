use std::io::{self, Read, Seek};
use std::sync::Arc;

use super::{
    AudioBlock, DecodeError, ElementaryStream, MovieMetadata, Mp2Audio, MpegVideo, PacketKind,
    ProgramStream, VideoFrame, bits::invalid,
};

pub trait MovieInput: Read + Seek + Send {}
impl<T: Read + Seek + Send> MovieInput for T {}
pub(super) type Input = Box<dyn MovieInput>;

enum Backend {
    #[cfg(windows)]
    Asf(Box<super::windows::AsfMovie>),
    Mpeg {
        video: Option<Box<MpegVideo<ElementaryStream<Input>>>>,
        audio: Option<Box<Mp2Audio<ElementaryStream<Input>>>>,
    },
}

/// A decode-only movie reader. Open it on the decoding worker. Both inputs
/// must address the same immutable bytes and have independent seek positions
/// (open twice; do not assume File::try_clone supplies independent cursors).
/// All metadata is available on return. Header scans use bounded storage;
/// audio/video traversal discards other streams instead of queuing them.
pub struct MovieDecoder {
    metadata: MovieMetadata,
    backend: Backend,
}

impl MovieDecoder {
    pub fn open<V: MovieInput + 'static, A: MovieInput + 'static>(
        mut video: V,
        mut audio: A,
    ) -> io::Result<Self> {
        video.rewind()?;
        audio.rewind()?;
        let mut prefix = [0; 4];
        video.read_exact(&mut prefix)?;
        video.rewind()?;
        if prefix == [0x30, 0x26, 0xb2, 0x75] {
            #[cfg(windows)]
            {
                let (backend, metadata) =
                    super::windows::AsfMovie::open(Box::new(video), Box::new(audio))?;
                return Ok(Self {
                    metadata,
                    backend: Backend::Asf(Box::new(backend)),
                });
            }
            #[cfg(not(windows))]
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "ASF decoding requires system Media Foundation codecs",
            ));
        }
        if prefix != [0, 0, 1, 0xba] && prefix[..3] != [0, 0, 1] {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported movie container",
            ));
        }
        let mut stream = ProgramStream::new(&mut video);
        let (mut video_id, mut audio_id) = (None, None);
        while let Some(packet) = stream.next_packet()? {
            match packet.kind {
                PacketKind::Video(id) => {
                    video_id.get_or_insert(id);
                }
                PacketKind::Audio(id) => {
                    audio_id.get_or_insert(id);
                }
            }
            if video_id.is_some() && audio_id.is_some() {
                break;
            }
        }
        drop(stream);
        video.rewind()?;
        let mut video: Option<Box<MpegVideo<ElementaryStream<Input>>>> = video_id
            .map(|id| Box::new(MpegVideo::from_program_stream(Box::new(video) as Input, id)));
        let mut audio: Option<Box<Mp2Audio<ElementaryStream<Input>>>> = audio_id
            .map(|id| Box::new(Mp2Audio::from_program_stream(Box::new(audio) as Input, id)));
        let v = video
            .as_mut()
            .map(|v| v.scan_headers())
            .transpose()?
            .flatten();
        let a = audio
            .as_mut()
            .map(|a| a.scan_headers())
            .transpose()?
            .flatten();
        let start = v
            .as_ref()
            .map(|v| v.start)
            .into_iter()
            .chain(a.as_ref().map(|a| a.start))
            .min()
            .ok_or_else(|| invalid("movie contains no access units"))?;
        let end = v
            .as_ref()
            .map(|v| v.end)
            .into_iter()
            .chain(a.as_ref().map(|a| a.end))
            .max()
            .unwrap();
        let metadata = MovieMetadata {
            video: v.map(|v| v.format),
            audio: a.map(|a| a.format),
            start,
            duration: Some(end.checked_sub(start)?),
        };
        let mut result = Self {
            metadata,
            backend: Backend::Mpeg { video, audio },
        };
        result.rewind()?;
        Ok(result)
    }

    pub fn metadata(&self) -> &MovieMetadata {
        &self.metadata
    }
    pub fn next_video(&mut self) -> Result<Option<Arc<VideoFrame>>, DecodeError> {
        match &mut self.backend {
            #[cfg(windows)]
            Backend::Asf(movie) => movie.next_video(),
            Backend::Mpeg { video, .. } => video.as_mut().map_or(Ok(None), |v| v.next_frame()),
        }
    }
    pub fn next_audio(&mut self) -> Result<Option<AudioBlock>, DecodeError> {
        match &mut self.backend {
            #[cfg(windows)]
            Backend::Asf(movie) => movie.next_audio(),
            Backend::Mpeg { audio, .. } => audio.as_mut().map_or(Ok(None), |a| a.next_block()),
        }
    }
    pub fn rewind(&mut self) -> io::Result<()> {
        match &mut self.backend {
            #[cfg(windows)]
            Backend::Asf(movie) => movie.rewind()?,
            Backend::Mpeg { video, audio } => {
                if let Some(video) = video {
                    video.rewind()?;
                }
                if let Some(audio) = audio {
                    audio.rewind()?;
                }
            }
        }
        Ok(())
    }
}
