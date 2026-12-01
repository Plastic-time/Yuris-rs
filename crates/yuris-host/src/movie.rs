//! Streaming movie data. Timestamps use the MPEG 90 kHz clock.

mod ps;

pub use ps::{Packet, PacketKind, ProgramStream, Timestamp};

#[cfg(test)]
mod tests;
