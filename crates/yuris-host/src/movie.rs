//! Streaming movie data. Timestamps use the MPEG 90 kHz clock.

mod ps;
mod bits;
mod tables;
mod transform;

pub use ps::{Packet, PacketKind, ProgramStream, Timestamp};

#[cfg(test)]
mod tests;
