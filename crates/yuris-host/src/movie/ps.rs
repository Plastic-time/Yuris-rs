use super::{FailureClass, MovieStream, diagnostics::Diagnostics};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

struct Tracked<R> {
    source: R,
    failed: bool,
    position: u64,
}
impl<R: Read> Read for Tracked<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self.source.read(out) {
            Ok(n) => {
                self.position += n as u64;
                Ok(n)
            }
            Err(e) => {
                self.failed |= e.kind() != io::ErrorKind::Interrupted;
                Err(e)
            }
        }
    }
}
impl<R: Seek> Seek for Tracked<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let result = self.source.seek(to);
        if let Ok(position) = result {
            self.position = position;
        } else {
            self.failed = true;
        }
        result
    }
}

/// An extended MPEG timestamp, in units of 1/90,000 second. Values before
/// the first clock reference may be negative; presentation order can differ
/// from decode order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketKind {
    Audio(u8),
    Video(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    pub kind: PacketKind,
    pub pts: Option<Timestamp>,
    pub dts: Option<Timestamp>,
    pub scr: Option<Timestamp>,
    pub data: Vec<u8>,
    pub truncated: bool,
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// 16 stuffing bytes, a buffer size and two timestamps.
const PES_HEADER: usize = 16 + 2 + 10;
const WRAP: i64 = 1 << 33;
/// A unit is presented soon after its packet arrives. A time stamp further
/// from its pack clock is damaged, unless the next one agrees with it.
const FAR: i64 = 10 * 90_000;
/// A pack clock that moved about half of its range has no known direction.
const LOST_CLOCK: i64 = WRAP / 8 * 3;

fn extend(raw: u64, reference: Option<Timestamp>) -> io::Result<Timestamp> {
    let raw = raw as i64;
    let Some(Timestamp(reference)) = reference else {
        // Start in the signed epoch nearest zero. Encoders can place the
        // initial SCR just before zero and the first PTS just after it.
        return Ok(Timestamp((raw + WRAP / 2).rem_euclid(WRAP) - WRAP / 2));
    };
    let delta = (raw - reference.rem_euclid(WRAP) + WRAP / 2).rem_euclid(WRAP) - WRAP / 2;
    reference
        .checked_add(delta)
        .map(Timestamp)
        .ok_or_else(|| invalid("timestamp overflow"))
}

// ISO/IEC 11172-1, timestamp syntax: 3+15+15 data bits separated by
// marker bits. Prefixes 0010, 0011 and 0001 distinguish PTS and DTS.
fn stamp(bytes: &[u8], prefix: u8) -> io::Result<u64> {
    if bytes.len() < 5 || bytes[0] >> 4 != prefix || bytes[0] & bytes[2] & bytes[4] & 1 == 0 {
        return Err(invalid("invalid timestamp markers"));
    }
    Ok((u64::from(bytes[0] & 14) << 29)
        | (u64::from(bytes[1]) << 22)
        | (u64::from(bytes[2] & 254) << 14)
        | (u64::from(bytes[3]) << 7)
        | u64::from(bytes[4] >> 1))
}

/// MPEG-1 program-stream demultiplexer. At most one 65,535-byte PES packet
/// and a 16 KiB input buffer are retained. It does not accumulate the other
/// stream when audio and video are interleaved far apart.
pub struct ProgramStream<R> {
    reader: BufReader<Tracked<R>>,
    scr: Option<Timestamp>,
    clock: Option<Timestamp>,
    /// Added to the times of a stream joined on after an end code.
    shift: i64,
    /// The last record was an end code.
    boundary: bool,
    /// The last pack clock that the one before it or a time stamp agrees with.
    trusted: Option<Timestamp>,
    /// The end of the part before the last end code and the shift of that part,
    /// until a clock of the joined part is confirmed.
    join: Option<(Timestamp, i64)>,
    /// The last time stamp of every stream if it was far from its pack clock.
    far: [Option<Timestamp>; 48],
    ended: bool,
    deferred: Option<io::Error>,
    complete_record: bool,
    /// Whether an MPEG-1 pack was read: the file cannot be MPEG-2 then.
    mpeg1: bool,
    resync_until: u64,
    pub(super) diagnostics: Diagnostics,
    class: FailureClass,
    pub(super) bounds: Option<(u8, u8)>,
    pub(super) probe_limit: Option<(u64, Arc<AtomicBool>)>,
    pub(super) probe_stopped: bool,
}

impl<R: Read + Seek> ProgramStream<R> {
    pub fn new(source: R) -> Self {
        Self {
            reader: BufReader::with_capacity(
                16 * 1024,
                Tracked {
                    source,
                    failed: false,
                    position: 0,
                },
            ),
            scr: None,
            clock: None,
            shift: 0,
            boundary: false,
            trusted: None,
            join: None,
            far: [None; 48],
            ended: false,
            deferred: None,
            complete_record: false,
            mpeg1: false,
            resync_until: 0,
            diagnostics: Diagnostics::default(),
            class: FailureClass::Fatal,
            bounds: None,
            probe_limit: None,
            probe_stopped: false,
        }
    }

    pub fn rewind(&mut self) -> io::Result<()> {
        self.reader.seek(SeekFrom::Start(0))?;
        self.scr = None;
        self.clock = None;
        self.shift = 0;
        self.boundary = false;
        self.trusted = None;
        self.join = None;
        self.far = [None; 48];
        self.ended = false;
        self.deferred = None;
        self.complete_record = false;
        self.mpeg1 = false;
        self.resync_until = 0;
        self.reader.get_mut().failed = false;
        self.bounds = None;
        self.probe_stopped = false;
        Ok(())
    }

    pub fn failure_class(&self) -> FailureClass {
        self.class
    }
    pub(super) fn input_failed(&self) -> bool {
        self.reader.get_ref().failed
    }
    pub fn position(&self) -> u64 {
        self.reader
            .get_ref()
            .position
            .saturating_sub(self.reader.buffer().len() as u64)
    }
    pub(super) fn source_mut(&mut self) -> &mut R {
        &mut self.reader.get_mut().source
    }

    fn length(&mut self) -> io::Result<usize> {
        Ok((usize::from(self.byte()?) << 8) | usize::from(self.byte()?))
    }

    /// The available bytes of a record. A short read leaves its error deferred.
    fn payload(&mut self, length: usize) -> Vec<u8> {
        let mut bytes = vec![0; length];
        let mut filled = 0;
        while filled < length {
            match self.reader.read(&mut bytes[filled..]) {
                Ok(0) => {
                    self.deferred = Some(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "truncated PES payload",
                    ));
                    break;
                }
                Ok(count) => filled += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    self.deferred = Some(error);
                    break;
                }
            }
        }
        bytes.truncate(filled);
        bytes
    }

    fn byte(&mut self) -> io::Result<u8> {
        let mut value = [0];
        self.reader.read_exact(&mut value)?;
        Ok(value[0])
    }

    fn code(&mut self) -> io::Result<Option<u8>> {
        let mut prefix = u32::MAX;
        let mut seen = false;
        loop {
            if self.probe_limit.as_ref().is_some_and(|(limit, ready)| {
                self.position() >= *limit && ready.load(Ordering::Acquire)
            }) {
                self.probe_stopped = true;
                return Ok(None);
            }
            let mut value = [0];
            let count = match self.reader.read(&mut value) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                result => result?,
            };
            if count == 0 {
                if self.boundary {
                    // Bytes after an end code need not be a stream.
                    return Ok(None);
                }
                if seen && self.complete_record {
                    self.diagnostics.record(
                        MovieStream::Container,
                        self.position(),
                        FailureClass::Recoverable,
                        "unverified trailing bytes or incomplete end marker",
                    );
                }
                // A cut start-code prefix is not a complete stream end.
                if seen && prefix & 0xff == 0 && !self.complete_record {
                    return Err(invalid("truncated start code"));
                }
                return Ok(None);
            }
            seen = true;
            prefix = (prefix << 8) | u32::from(value[0]);
            if prefix & 0xffffff == 1 {
                let code = self.byte()?;
                // Inside a packet with a damaged header, elementary codes are
                // its payload. Only the next record is worth stopping at.
                if code < 0xb9 && self.position() <= self.resync_until {
                    prefix = u32::MAX;
                    continue;
                }
                return Ok(Some(code));
            }
        }
    }

    pub fn next_packet(&mut self) -> io::Result<Option<Packet>> {
        let offset = self.position();
        if let Some(error) = self.deferred.take() {
            self.ended = true;
            self.class = FailureClass::Fatal;
            self.diagnostics
                .record(MovieStream::Container, offset, self.class, &error);
            return Err(error);
        }
        if self.ended {
            return Ok(None);
        }
        let result = self.read_packet();
        if let Err(error) = &result {
            self.class = if error.kind() == io::ErrorKind::InvalidData
                && !self.reader.get_ref().failed
                && !self.ended
            {
                FailureClass::Recoverable
            } else {
                FailureClass::Fatal
            };
            self.ended |= self.class == FailureClass::Fatal;
            self.diagnostics
                .record(MovieStream::Container, offset, self.class, error);
        }
        result
    }

    fn read_packet(&mut self) -> io::Result<Option<Packet>> {
        loop {
            let code = match self.code() {
                Ok(Some(code)) => code,
                Ok(None) => break,
                Err(_) if self.boundary && !self.input_failed() => break,
                Err(error) => return Err(error),
            };
            match code {
                0xb9 => {
                    self.boundary = true;
                    match self.trusted.take() {
                        Some(end) => self.join = Some((end, self.shift)),
                        // Without a usable clock there is nothing to join to.
                        None if self.join.is_none() => (self.scr, self.clock) = (None, None),
                        None => {}
                    }
                }
                0xba => match self.pack() {
                    Err(error)
                        if self.boundary
                            && error.kind() != io::ErrorKind::Unsupported
                            && !self.input_failed() => {}
                    result => result?,
                },
                // Only another pack continues the stream after an end code.
                _ if self.boundary => {}
                0xbb => {
                    let length = self.length()?;
                    // Six fixed bytes and three for each of the stream ids.
                    if !(6..=6 + 3 * 72).contains(&length) || (length - 6) % 3 != 0 {
                        return Err(invalid("invalid system header length"));
                    }
                    let bytes = self.payload(length);
                    if let Some(error) = self.deferred.take() {
                        self.ended = true;
                        return Err(error);
                    }
                    self.complete_record = true;
                    if bytes[0] & 0x80 != 0 && bytes[2] & 1 != 0 && bytes[4] & 0x20 != 0 {
                        // A file can list its streams over several headers.
                        let (audio, video) = self.bounds.unwrap_or_default();
                        self.bounds = Some((audio.max(bytes[3] >> 2), video.max(bytes[4] & 31)));
                    }
                }
                0xc0..=0xef => {
                    let length = self.length()?;
                    let end = self.position() + length as u64;
                    // The payload is only read for a valid header. A damaged
                    // length must not cost a whole packet for every start code.
                    let mut bytes = self.payload(length.min(PES_HEADER));
                    let (header, pts, dts) = match self.pes_header(code, &bytes) {
                        Ok(header) => header,
                        Err(error) => {
                            // A damaged length can swallow the following pack/PES.
                            // Resume at its prefix rather than discarding that packet.
                            let next = bytes
                                .windows(4)
                                .position(|w| w[..3] == [0, 0, 1] && w[3] >= 0xb9);
                            let Some(next) = next
                                .or((self.deferred.is_none())
                                    .then(|| bytes.len().saturating_sub(3)))
                            else {
                                self.ended = true;
                                return Err(self.deferred.take().unwrap_or(error));
                            };
                            self.deferred = None;
                            self.resync_until = end;
                            self.reader.seek_relative(-((bytes.len() - next) as i64))?;
                            return Err(error);
                        }
                    };
                    if self.deferred.is_none() {
                        let rest = self.payload(length - bytes.len());
                        bytes.extend(rest);
                    }
                    let truncated = bytes.len() != length;
                    self.complete_record |= !truncated;
                    self.ended |= truncated;
                    bytes.drain(..header);
                    return Ok(Some(Packet {
                        kind: match code {
                            0xc0..=0xdf => PacketKind::Audio(code - 0xc0),
                            _ => PacketKind::Video(code - 0xe0),
                        },
                        pts: self.shifted(pts),
                        dts: self.shifted(dts),
                        scr: self.shifted(self.scr),
                        data: bytes,
                        truncated,
                    }));
                }
                0xbc..=0xff => {
                    let length = self.length()?;
                    self.payload(length);
                    if let Some(error) = self.deferred.take() {
                        self.ended = true;
                        return Err(error);
                    }
                    self.complete_record = true;
                }
                _ => return Err(invalid("elementary start code outside a PES packet")),
            }
        }
        self.ended = true;
        Ok(None)
    }

    fn pack(&mut self) -> io::Result<()> {
        let first = self.byte()?;
        if first & 0xc4 == 0x44 && !self.mpeg1 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "MPEG-2 program streams are not decoded",
            ));
        }
        let mut header = [0; 8];
        header[0] = first;
        self.reader.read_exact(&mut header[1..])?;
        let raw = stamp(&header[..5], 2)?;
        if header[5] & 0x80 == 0 || header[7] & 1 == 0 {
            return Err(invalid("invalid pack rate markers"));
        }
        self.mpeg1 = true;
        self.complete_record = true;
        let last = if self.boundary {
            None
        } else {
            self.scr.or(self.clock)
        };
        let mut scr = extend(raw, last.or(self.join.map(|(end, _)| end)))?;
        let moved = last.is_none_or(|last| (scr.0 - last.0).abs() > FAR);
        if moved && let Some((end, shift)) = self.join {
            // Another part starts here, or the first clock of it was damaged.
            // A part that does not go on continues where the one before ends.
            scr = extend(raw, Some(end))?;
            self.shift = if (0..=FAR).contains(&(scr.0 - end.0)) {
                shift
            } else {
                shift
                    .checked_add(end.0 - scr.0)
                    .ok_or_else(|| invalid("timestamp overflow"))?
            };
        } else if let Some(last) = last {
            if (scr.0 - last.0).abs() >= LOST_CLOCK {
                // Extending other times from it could add the whole range.
                self.scr = None;
                return Err(invalid("pack clock is far from the previous one"));
            }
            if !moved {
                self.trust(scr);
            }
        }
        self.boundary = false;
        self.scr = Some(scr);
        self.clock = self.scr;
        Ok(())
    }

    fn trust(&mut self, scr: Timestamp) {
        self.trusted = Some(scr);
        self.join = None;
    }

    fn shifted(&self, time: Option<Timestamp>) -> Option<Timestamp> {
        time.map(|time| Timestamp(time.0.saturating_add(self.shift)))
    }

    /// Whether a time stamp can be used with the pack it came in.
    fn plausible(&mut self, code: u8, time: Timestamp) -> bool {
        let near = |other: Timestamp| (time.0 - other.0).abs() <= FAR;
        let far = &mut self.far[usize::from(code - 0xc0)];
        if self.scr.or(self.clock).is_none_or(near) {
            *far = None;
            if let Some(scr) = self.scr {
                self.trust(scr);
            }
            return true;
        }
        // The clock of a joined part is wrong until something agrees with it.
        far.replace(time).is_some_and(near) && self.join.is_none()
    }

    fn pes_header(
        &mut self,
        code: u8,
        bytes: &[u8],
    ) -> io::Result<(usize, Option<Timestamp>, Option<Timestamp>)> {
        let mut offset = 0;
        while bytes.get(offset) == Some(&0xff) {
            offset += 1;
            if offset > 16 {
                return Err(invalid("too much PES stuffing"));
            }
        }
        if bytes.get(offset).is_some_and(|byte| byte & 0xc0 == 0x40) {
            offset += 2;
        }
        let first = *bytes
            .get(offset)
            .ok_or_else(|| invalid("truncated PES header"))?;
        let reference = self.scr.or(self.clock);
        let (size, mut pts, mut dts) = match first >> 4 {
            2 => (
                5,
                Some(extend(stamp(&bytes[offset..], 2)?, reference)?),
                None,
            ),
            3 => {
                if bytes.len() - offset < 10 {
                    return Err(invalid("truncated PTS/DTS"));
                }
                let pts = extend(stamp(&bytes[offset..], 3)?, reference)?;
                let dts = extend(stamp(&bytes[offset + 5..], 1)?, reference)?;
                (10, Some(pts), Some(dts))
            }
            _ if first == 0x0f => (1, None, None),
            _ => return Err(invalid("invalid MPEG-1 PES header")),
        };
        let damaged = match (pts, dts) {
            (Some(pts), Some(dts)) if (pts.0 - dts.0).abs() > FAR => true,
            _ => dts.or(pts).is_some_and(|time| !self.plausible(code, time)),
        };
        if damaged {
            self.diagnostics.record(
                MovieStream::Container,
                self.position(),
                FailureClass::Recoverable,
                "time stamp is far from its clock; infer presentation time",
            );
            (pts, dts) = (None, None);
        }
        if let Some(clock) = dts.or(pts) {
            self.clock = Some(clock);
        }
        Ok((offset + size, pts, dts))
    }
}
