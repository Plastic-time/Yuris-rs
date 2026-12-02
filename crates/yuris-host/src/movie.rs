//! Bounded, decode-only movie input with exact presentation timestamps.

mod bits;
mod diagnostics;
mod elementary;
mod error;
mod metadata;
mod mp2;
mod pcm;
mod playback;
mod present;
mod ps;
mod reader;
mod tables;
mod time;
mod transform;
mod video;
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

pub use diagnostics::{MovieDiagnostics, MovieIssue, MovieStream};
pub use elementary::ElementaryStream;
pub use error::{DecodeError, FailureClass};
pub use metadata::{
    AudioFormat, ColorMatrix, ColorRange, MovieMetadata, Ratio, VideoAperture, VideoFormat,
    bt601_limited_rgb,
};
pub use mp2::{AudioBlock, Mp2Audio};
pub use pcm::MoviePcm;
pub use playback::{MovieAudioBus, MovieDevice, MoviePlayback, PresentedMovie, time_ns};
pub use present::{MovieSurface, PlaybackStorage};
pub use ps::{Packet, PacketKind, ProgramStream, Timestamp};
pub use reader::{MovieDecoder, MovieInput};
pub use time::{FrameTiming, MediaTime, PacketClock, TimestampOrigin};
pub use video::{MpegVideo, VideoFrame};

#[cfg(test)]
mod tests;
