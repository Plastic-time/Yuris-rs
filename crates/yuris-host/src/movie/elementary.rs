use std::collections::VecDeque;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::mpsc::{Receiver, Sender};

use super::{
    FailureClass, MovieStream, Packet, PacketClock, PacketKind, ProgramStream,
    diagnostics::Diagnostics,
};

struct ClockRange {
    start: u64,
    end: u64,
    clock: PacketClock,
    used: bool,
}

pub(super) type ClockReader<R> = fn(&mut R, u64, bool) -> Option<PacketClock>;

/// An independently traversed elementary stream. Other stream packets are
/// discarded, so a caller cannot accumulate the rest of a movie in memory.
pub struct ElementaryStream<R> {
    stream: ProgramStream<R>,
    kind: PacketKind,
    packet: Vec<u8>,
    position: usize,
    delivered: u64,
    produced: u64,
    clocks: VecDeque<ClockRange>,
    automatic_retention: bool,
    keep_from: u64,
    packets: Option<Receiver<Packet>>,
    requests: Option<Sender<()>>,
    diagnostics: Diagnostics,
    select_first: bool,
}

impl<R: Read + Seek> ElementaryStream<R> {
    pub fn new(source: R, kind: PacketKind) -> Self {
        Self {
            stream: ProgramStream::new(source),
            kind,
            packet: Vec::new(),
            position: 0,
            delivered: 0,
            produced: 0,
            clocks: VecDeque::new(),
            automatic_retention: true,
            keep_from: 0,
            packets: None,
            requests: None,
            diagnostics: Diagnostics::default(),
            select_first: false,
        }
    }
    pub(super) fn first(source: R, video: bool) -> Self {
        let mut result = Self::new(
            source,
            if video {
                PacketKind::Video(0)
            } else {
                PacketKind::Audio(0)
            },
        );
        result.select_first = true;
        result
    }

    /// Applies to a stream that has not been read yet.
    pub(super) fn select(&mut self, kind: PacketKind) {
        self.kind = kind;
        self.select_first = false;
    }

    pub(super) fn diagnostics(&mut self, diagnostics: Diagnostics) {
        self.stream.diagnostics = diagnostics.clone();
        self.diagnostics = diagnostics;
    }

    pub(super) fn source_mut(&mut self) -> &mut R {
        self.stream.source_mut()
    }

    pub(super) fn notify_packet_requests(&mut self, sender: Sender<()>) {
        self.requests = Some(sender);
    }

    pub(super) fn clock(&mut self, offset: u64, consume: bool) -> Option<PacketClock> {
        let range = self
            .clocks
            .iter_mut()
            .find(|range| range.start <= offset && offset < range.end)?;
        let clock = if range.used {
            PacketClock {
                pts: None,
                dts: None,
                scr: range.clock.scr,
            }
        } else {
            range.clock
        };
        range.used |= consume;
        Some(clock)
    }

    pub(super) fn manual_retention(&mut self) {
        self.automatic_retention = false;
    }

    pub(super) fn retain_from(&mut self, offset: u64) {
        self.keep_from = offset;
        self.trim();
    }

    fn trim(&mut self) {
        let from = if self.automatic_retention {
            self.delivered.saturating_sub(3)
        } else {
            self.keep_from
        };
        while self.clocks.front().is_some_and(|range| range.end <= from) {
            self.clocks.pop_front();
        }
    }
}

impl<R: Read + Seek> Read for ElementaryStream<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        self.trim();
        while self.position == self.packet.len() {
            let packet = if let Some(packets) = &self.packets {
                if let Some(requests) = &self.requests {
                    let _ = requests.send(());
                }
                packets.recv().ok()
            } else {
                loop {
                    match self.stream.next_packet() {
                        Err(_) if self.stream.failure_class() == FailureClass::Recoverable => {
                            continue;
                        }
                        result => break result?,
                    }
                }
            };
            let Some(packet) = packet else {
                return Ok(0);
            };
            if self.select_first
                && std::mem::discriminant(&packet.kind) == std::mem::discriminant(&self.kind)
            {
                self.kind = packet.kind;
                self.select_first = false;
            }
            if self.packets.is_none() && packet.kind != self.kind {
                continue;
            }
            if !packet.data.is_empty() {
                if self.clocks.len() == 4096 {
                    let lost = self.clocks.pop_front().unwrap();
                    self.diagnostics.record(
                        match self.kind {
                            PacketKind::Video(_) => MovieStream::Video,
                            PacketKind::Audio(_) => MovieStream::Audio,
                        },
                        lost.start,
                        FailureClass::Recoverable,
                        "packet clock retention exceeded; infer presentation time",
                    );
                }
                let end = self
                    .produced
                    .checked_add(packet.data.len() as u64)
                    .ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "elementary byte offset overflow",
                        )
                    })?;
                self.clocks.try_reserve(1).map_err(io::Error::other)?;
                self.clocks.push_back(ClockRange {
                    start: self.produced,
                    end,
                    clock: PacketClock::from(&packet),
                    used: false,
                });
                self.produced = end;
            }
            self.packet = packet.data;
            self.position = 0;
        }
        let count = output.len().min(self.packet.len() - self.position);
        output[..count].copy_from_slice(&self.packet[self.position..self.position + count]);
        self.position += count;
        self.delivered += count as u64;
        Ok(count)
    }
}

pub(super) type PacketReader = ElementaryStream<std::io::Cursor<[u8; 0]>>;
impl PacketReader {
    pub(super) fn from_packets(
        packets: Receiver<Packet>,
        kind: PacketKind,
        diagnostics: Diagnostics,
    ) -> Self {
        let mut result = Self::new(std::io::Cursor::new([]), kind);
        result.packets = Some(packets);
        result.diagnostics(diagnostics);
        result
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
        self.delivered = 0;
        self.produced = 0;
        self.clocks.clear();
        self.keep_from = 0;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn excessive_clock_fragmentation_evicts_oldest_without_ending_the_stream() {
        let mut bytes = Vec::new();
        for _ in 0..5000 {
            bytes.extend([0, 0, 1, 0xc0, 0, 2, 15, 42]);
        }
        let mut stream = ElementaryStream::new(Cursor::new(bytes), PacketKind::Audio(0));
        stream.manual_retention();
        let mut output = Vec::new();
        stream.read_to_end(&mut output).unwrap();
        assert_eq!(output, [42; 5000]);
        assert_eq!(stream.clocks.len(), 4096);
        assert!(stream.clock(0, true).is_none());
        assert!(stream.clock(4999, true).is_some());
        let diagnostics = stream.diagnostics.snapshot();
        assert_eq!(diagnostics.total, 904);
        assert_eq!(diagnostics.issues.len(), 64);
        assert!(
            diagnostics
                .issues
                .iter()
                .all(|issue| issue.stream == MovieStream::Audio)
        );
    }

    #[test]
    fn packet_clock_retention_is_bounded_by_the_consumer_window() {
        let mut bytes = Vec::new();
        for _ in 0..12_000 {
            bytes.extend([0, 0, 1, 0xc0, 0, 2, 15, 42]);
        }
        for manual in [false, true] {
            let mut stream = ElementaryStream::new(Cursor::new(&bytes), PacketKind::Audio(0));
            if manual {
                stream.manual_retention();
            }
            for offset in 0..12_000_u64 {
                if manual {
                    stream.retain_from(offset.saturating_sub(2048));
                }
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                assert_eq!(byte, [42]);
                assert!(stream.clocks.len() <= if manual { 2049 } else { 4 });
                assert!(stream.clock(offset, true).is_some());
            }
            stream.rewind().unwrap();
            assert!(stream.clocks.is_empty());
        }
    }
}
