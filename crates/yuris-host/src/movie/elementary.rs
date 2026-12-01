use std::io::{self, Read, Seek, SeekFrom};

use super::{PacketKind, ProgramStream};

/// An independently traversed elementary stream. Other stream packets are
/// discarded, so a caller cannot accumulate the rest of a movie in memory.
pub struct ElementaryStream<R> {
    stream: ProgramStream<R>,
    kind: PacketKind,
    packet: Vec<u8>,
    position: usize,
}

impl<R: Read + Seek> ElementaryStream<R> {
    pub fn new(source: R, kind: PacketKind) -> Self {
        Self {
            stream: ProgramStream::new(source),
            kind,
            packet: Vec::new(),
            position: 0,
        }
    }
}

impl<R: Read + Seek> Read for ElementaryStream<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        while self.position == self.packet.len() {
            let Some(packet) = self.stream.next_packet()? else {
                return Ok(0);
            };
            if packet.kind != self.kind {
                continue;
            }
            self.packet = packet.data;
            self.position = 0;
        }
        let count = output.len().min(self.packet.len() - self.position);
        output[..count].copy_from_slice(&self.packet[self.position..self.position + count]);
        self.position += count;
        Ok(count)
    }
}

impl<R: Read + Seek> Seek for ElementaryStream<R> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        if position != SeekFrom::Start(0) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "elementary streams only support rewinding",
            ));
        }
        self.stream.rewind()?;
        self.packet.clear();
        self.position = 0;
        Ok(0)
    }
}
