//! Streaming movie data. Timestamps use the MPEG 90 kHz clock.

mod bits;
mod elementary;
mod error;
mod mp2;
mod ps;
mod tables;
mod time;
mod transform;
mod video;

pub use elementary::ElementaryStream;
pub use error::{DecodeError, FailureClass};
pub use mp2::{AudioBlock, Mp2Audio};
pub use ps::{Packet, PacketKind, ProgramStream, Timestamp};
pub use time::{FrameTiming, MediaTime, PacketClock, TimestampOrigin};
pub use video::{MpegVideo, VideoFrame};

#[cfg(test)]
mod tests;
