use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::bits::{Bits, invalid};
use super::elementary::{ClockReader, PacketReader};
use super::metadata::{StreamInfo, frame_rate};
use super::{
    DecodeError, ElementaryStream, FailureClass, FrameTiming, MediaTime, PacketClock, PacketKind,
    VideoFormat,
};
use super::{MovieStream, diagnostics::Diagnostics};
use super::{tables, transform::inverse_dct};

#[cfg(test)]
mod tests;

const MAX_SLICE: usize = 8 * 1024 * 1024;
const MAX_CACHE: usize = 64 * 1024 * 1024;

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
// ITU-T H.262, Table 7-3 (the MPEG-1 default intra matrix).
const INTRA_MATRIX: [u8; 64] = [
    8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 34, 38,
    22, 22, 26, 27, 29, 34, 37, 40, 22, 26, 27, 29, 32, 35, 40, 48, 26, 27, 29, 32, 35, 40, 48, 58,
    26, 27, 29, 34, 38, 46, 56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];

/// A decoded 4:2:0 picture. Rows include macroblock padding; only width by
/// height pixels (ceil(width/2) by ceil(height/2) for chroma) are displayed.
#[derive(Debug)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub chroma_stride: usize,
    pub y: Vec<u8>,
    pub cb: Vec<u8>,
    pub cr: Vec<u8>,
    pub aspect_ratio_code: u8,
    pub frame_rate_code: u8,
    pub temporal_reference: u16,
    pub picture_type: u8,
    /// Byte position of the picture start code in the elementary stream.
    pub offset: u64,
    pub damaged: bool,
    pub timing: FrameTiming,
    pub format: VideoFormat,
    pub(super) covered: Vec<bool>,
}

#[derive(Clone)]
struct Sequence {
    width: u32,
    height: u32,
    aspect: u8,
    rate: u8,
    intra: [u8; 64],
    non_intra: [u8; 64],
}

impl Sequence {
    fn parse(bytes: &[u8]) -> io::Result<Self> {
        let mut bits = Bits::new(bytes);
        let width = bits.read(12)?;
        let height = bits.read(12)?;
        let aspect = bits.read(4)? as u8;
        let rate = bits.read(4)? as u8;
        bits.read(18)?;
        if bits.read(1)? != 1 {
            return Err(invalid("sequence marker is missing"));
        }
        bits.read(11)?;
        if width == 0 || height == 0 || !(1..=8).contains(&rate) || !(1..=14).contains(&aspect) {
            return Err(invalid("invalid sequence size, aspect or frame rate"));
        }
        let stride = (width as usize).div_ceil(16) * 16;
        let rows = (height as usize).div_ceil(16) * 16;
        // Three reference/work pictures, the bounded input slice and its
        // allocation growth all fit before allocating a decoded plane.
        let bytes = stride
            .checked_mul(rows)
            .and_then(|n| n.checked_mul(9))
            .map(|n| n / 2);
        if bytes.is_none_or(|n| n > MAX_CACHE - 2 * MAX_SLICE - 768 * 1024) {
            return Err(invalid("video work buffers exceed 64 MiB"));
        }
        let mut sequence = Self {
            width,
            height,
            aspect,
            rate,
            intra: INTRA_MATRIX,
            non_intra: [16; 64],
        };
        for matrix in [&mut sequence.intra, &mut sequence.non_intra] {
            if bits.read(1)? != 0 {
                for &index in &ZIGZAG {
                    let value = bits.read(8)? as u8;
                    if value == 0 {
                        return Err(invalid("zero quantization matrix coefficient"));
                    }
                    matrix[index] = value;
                }
            }
        }
        Ok(sequence)
    }

    fn frame(&self, picture: &Picture, offset: u64) -> io::Result<VideoFrame> {
        let stride = (self.width as usize).div_ceil(16) * 16;
        let rows = (self.height as usize).div_ceil(16) * 16;
        Ok(VideoFrame {
            width: self.width,
            height: self.height,
            stride,
            chroma_stride: stride / 2,
            y: zeroed(stride * rows)?,
            cb: zeroed(stride * rows / 4)?,
            cr: zeroed(stride * rows / 4)?,
            aspect_ratio_code: self.aspect,
            frame_rate_code: self.rate,
            temporal_reference: picture.temporal,
            picture_type: picture.kind,
            offset,
            damaged: false,
            timing: FrameTiming::default(),
            format: VideoFormat::mpeg(self.width, self.height, self.aspect, self.rate)?,
            covered: zeroed(stride * rows / 256)?,
        })
    }
}

pub(super) fn zeroed<T: Default + Clone>(count: usize) -> io::Result<Vec<T>> {
    let mut data = Vec::new();
    data.try_reserve_exact(count).map_err(io::Error::other)?;
    data.resize(count, T::default());
    Ok(data)
}

struct Unit {
    code: u8,
    offset: u64,
    data: Vec<u8>,
    clock: Option<PacketClock>,
}

struct Units<R> {
    reader: BufReader<R>,
    pending: Option<(u8, u64, Option<PacketClock>)>,
    clock: Option<ClockReader<R>>,
    position: u64,
    /// Where the last unit starts, also a damaged one.
    start: u64,
    eof: bool,
    deferred: Option<io::Error>,
    source_failed: bool,
}

impl<R: Read> Units<R> {
    fn new(reader: R) -> Self {
        Self {
            reader: BufReader::with_capacity(16 * 1024, reader),
            pending: None,
            clock: None,
            position: 0,
            start: 0,
            eof: false,
            deferred: None,
            source_failed: false,
        }
    }

    fn byte(&mut self) -> io::Result<Option<u8>> {
        let mut byte = [0];
        loop {
            match self.reader.read(&mut byte) {
                Ok(0) => return Ok(None),
                Ok(_) => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    self.source_failed = true;
                    return Err(error);
                }
            }
        }
        self.position += 1;
        Ok(Some(byte[0]))
    }

    fn next(&mut self) -> io::Result<Option<Unit>> {
        if let Some(error) = self.deferred.take() {
            return Err(error);
        }
        if self.eof {
            return Ok(None);
        }
        let (code, offset, clock) = match self.pending.take() {
            Some(value) => value,
            None => {
                let mut prefix = u32::MAX;
                loop {
                    let Some(byte) = self.byte()? else {
                        self.eof = true;
                        return Ok(None);
                    };
                    prefix = (prefix << 8) | u32::from(byte);
                    if prefix & 0xffffff == 1 {
                        let code = self
                            .byte()?
                            .ok_or_else(|| invalid("truncated start code"))?;
                        let offset = self.position - 4;
                        let clock = self.packet_clock(code, offset);
                        break (code, offset, clock);
                    }
                }
            }
        };
        self.start = offset;
        let mut data = Vec::new();
        let mut prefix = u32::MAX;
        loop {
            let byte = match self.byte() {
                Ok(Some(byte)) => byte,
                Ok(None) => {
                    self.eof = true;
                    break;
                }
                Err(error) => {
                    self.eof = true;
                    self.deferred = Some(error);
                    break;
                }
            };
            prefix = (prefix << 8) | u32::from(byte);
            // Reserve before growth, with a power-of-two capacity bounded
            // separately from length. The three prefix bytes count as input.
            if data.len() == MAX_SLICE {
                return Err(invalid("video start-code unit exceeds 8 MiB"));
            }
            data.push(byte);
            if prefix & 0xffffff == 1 {
                data.truncate(data.len() - 3);
                let next = match self.byte() {
                    Ok(Some(code)) => code,
                    Ok(None) => {
                        self.eof = true;
                        self.deferred = Some(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "truncated start code",
                        ));
                        break;
                    }
                    Err(error) => {
                        self.eof = true;
                        self.deferred = Some(error);
                        break;
                    }
                };
                let next_offset = self.position - 4;
                let next_clock = self.packet_clock(next, next_offset);
                self.pending = Some((next, next_offset, next_clock));
                return Ok(Some(Unit {
                    code,
                    offset,
                    data,
                    clock,
                }));
            }
        }
        self.eof = true;
        Ok(Some(Unit {
            code,
            offset,
            data,
            clock,
        }))
    }

    fn packet_clock(&mut self, code: u8, offset: u64) -> Option<PacketClock> {
        if code != 0 {
            return None;
        }
        self.clock
            .and_then(|clock| clock(self.reader.get_mut(), offset, true))
    }
}

struct Picture {
    temporal: u16,
    kind: u8,
    full: [bool; 2],
    residual: [u8; 2],
}

/// References further apart than this are damage: temporal references count
/// every picture, and even a long run of B pictures stays well below it.
const REFERENCE_GAP: i64 = 64;

#[derive(Default)]
struct PictureClock {
    base: MediaTime,
    lead: Option<MediaTime>,
    reference_end: Option<MediaTime>,
    reference_index: Option<i64>,
}

impl PictureClock {
    fn picture(&mut self, unit: &Unit, rate: u8) -> io::Result<Picture> {
        let picture = Picture::parse(&unit.data);
        // A corrupt coding type still consumes this PES's first-AU timestamp.
        // Preserve that epoch when its temporal reference remains readable.
        if picture.is_err() && unit.data.len() >= 2 {
            let raw = (i64::from(unit.data[0]) << 2) | i64::from(unit.data[1] >> 6);
            let temporal = self.nearest(raw)?;
            if let Some(pts) = unit.clock.and_then(|c| c.pts) {
                let base = add_frames(MediaTime::new(pts.0, 90000)?, -temporal, rate)?;
                self.rebase(base)?;
            }
            // Only a lost reference is later than the previous one.
            let reference = self.reference_index.unwrap_or(-1);
            if (1..=REFERENCE_GAP).contains(&(temporal - reference)) {
                self.reference(temporal, add_frames(self.base, temporal, rate)?, rate)?;
            }
        }
        picture
    }

    fn rebase(&mut self, base: MediaTime) -> io::Result<()> {
        if self.lead.is_none() {
            self.lead = Some(base.checked_sub(self.base)?);
        }
        self.base = base;
        Ok(())
    }

    /// The value congruent to a ten-bit temporal reference that lies nearest
    /// to the last reference picture.
    fn nearest(&self, raw: i64) -> io::Result<i64> {
        let Some(reference) = self.reference_index else {
            return Ok(raw);
        };
        reference
            .checked_add((raw - reference.rem_euclid(1024) + 512).rem_euclid(1024) - 512)
            .ok_or_else(|| invalid("temporal reference overflow"))
    }

    fn reference(&mut self, temporal: i64, pts: MediaTime, rate: u8) -> io::Result<()> {
        self.reference_end = Some(add_frames(pts, 1, rate)?);
        self.reference_index = Some(temporal);
        Ok(())
    }

    fn timing(
        &mut self,
        picture: &Picture,
        rate: u8,
        clock: Option<PacketClock>,
    ) -> io::Result<FrameTiming> {
        // temporal_reference is modulo 1024, including in a long MPEG-1
        // GOP (H.262 D.9.13). B pictures precede the most recently decoded
        // reference, even when that reference crossed the modulo boundary.
        // With a lost reference they can follow the one that remains.
        let raw = i64::from(picture.temporal);
        let mut temporal = self.nearest(raw)?;
        if let Some(reference) = self.reference_index {
            let gap = temporal - reference;
            if picture.kind == 3 {
                if gap.abs() > REFERENCE_GAP {
                    temporal = reference - 1;
                }
            } else if gap <= 0 && raw <= REFERENCE_GAP {
                // The header of the next group was lost.
                self.next_gop();
                temporal = raw;
            } else if !(1..=REFERENCE_GAP).contains(&gap) {
                temporal = reference
                    .checked_add(1)
                    .ok_or_else(|| invalid("temporal reference overflow"))?;
            }
        } else if self.reference_end.is_some() && raw > REFERENCE_GAP {
            temporal = 0;
        }
        let inferred = add_frames(self.base, temporal, rate)?;
        let timing = FrameTiming::new(clock, inferred);
        if clock.is_some_and(|c| c.pts.is_some()) {
            self.rebase(add_frames(timing.pts, -temporal, rate)?)?;
        }
        if picture.kind != 3 {
            self.reference(temporal, timing.pts, rate)?;
        }
        Ok(timing)
    }
    fn next_gop(&mut self) {
        if let Some(end) = self.reference_end {
            self.base = end;
        }
        self.reference_index = None;
    }
}

impl Picture {
    fn parse(bytes: &[u8]) -> io::Result<Self> {
        let mut bits = Bits::new(bytes);
        let temporal = bits.read(10)? as u16;
        let kind = bits.read(3)? as u8;
        bits.read(16)?;
        if !(1..=4).contains(&kind) {
            return Err(invalid("invalid picture coding type"));
        }
        let mut result = Self {
            temporal,
            kind,
            full: [false; 2],
            residual: [0; 2],
        };
        for direction in 0..if kind == 3 { 2 } else { usize::from(kind == 2) } {
            result.full[direction] = bits.read(1)? != 0;
            let code = bits.read(3)?;
            if code == 0 {
                return Err(invalid("zero motion f_code"));
            }
            result.residual[direction] = code as u8 - 1;
        }
        while bits.read(1)? != 0 {
            bits.read(8)?;
        }
        Ok(result)
    }
}

/// MPEG-1 elementary-video decoder. Construction performs no read and opens
/// no device. The reader can be moved to a decoding worker when R is Send.
pub struct MpegVideo<R> {
    pub(super) playback_target: Option<(u32, u32)>,
    units: Units<R>,
    pending: Option<Unit>,
    sequence: Option<Sequence>,
    past: Option<Arc<VideoFrame>>,
    future: Option<Arc<VideoFrame>>,
    /// Whether `future` was returned ahead of B pictures that follow it.
    shown: bool,
    ready: Option<Arc<VideoFrame>>,
    mpeg1: bool,
    finished: bool,
    timeline: PictureClock,
    start: MediaTime,
    terminal: Option<io::Error>,
    pending_damage: bool,
    progress: u64,
    diagnostics: Diagnostics,
}

impl<R: Read> MpegVideo<R> {
    pub fn new(reader: R) -> Self {
        Self {
            playback_target: None,
            units: Units::new(reader),
            pending: None,
            sequence: None,
            past: None,
            future: None,
            shown: false,
            ready: None,
            mpeg1: false,
            finished: false,
            timeline: PictureClock::default(),
            start: MediaTime::default(),
            terminal: None,
            pending_damage: false,
            progress: 0,
            diagnostics: Diagnostics::default(),
        }
    }

    pub fn next_frame(&mut self) -> Result<Option<Arc<VideoFrame>>, DecodeError> {
        if self.finished {
            return Ok(None);
        }
        if let Some(error) = self.terminal.take() {
            if let Some(frame) = self.flush() {
                self.past = None;
                self.terminal = Some(error);
                return Ok(Some(frame));
            }
            self.finished = true;
            return Err(DecodeError::new(FailureClass::Fatal, error));
        }
        let before = (self.units.position, self.progress);
        match self.read_frame() {
            Ok(frame) => Ok(frame),
            Err(error) => {
                let consumed = self.units.position > before.0 || self.progress > before.1;
                let class = if error.kind() == io::ErrorKind::InvalidData
                    && consumed
                    && !self.units.source_failed
                {
                    FailureClass::Recoverable
                } else {
                    FailureClass::Fatal
                };
                if class == FailureClass::Fatal {
                    if let Some(frame) = self.flush() {
                        self.past = None;
                        self.terminal = Some(error);
                        return Ok(Some(frame));
                    }
                    self.finished = true;
                } else {
                    self.pending_damage = true;
                }
                self.diagnostics
                    .record(MovieStream::Video, self.units.start, class, &error);
                Err(DecodeError::new(class, error))
            }
        }
    }

    /// The held reference picture, unless it was already returned.
    fn flush(&mut self) -> Option<Arc<VideoFrame>> {
        let frame = self.future.take();
        if std::mem::take(&mut self.shown) {
            None
        } else {
            frame
        }
    }

    fn read_frame(&mut self) -> io::Result<Option<Arc<VideoFrame>>> {
        if self.finished {
            return Ok(None);
        }
        loop {
            if let Some(frame) = self.ready.take() {
                return Ok(Some(frame));
            }
            if self.terminal.is_some() {
                self.past = None;
                return Ok(self.flush());
            }
            let unit = match self.pending.take() {
                Some(unit) => Some(unit),
                None => self.units.next()?,
            };
            let Some(unit) = unit else {
                self.finished = true;
                self.past = None;
                return Ok(self.flush());
            };
            self.progress += 1;
            match unit.code {
                0xb3 => {
                    let sequence = Sequence::parse(&unit.data)?;
                    if let Some(target) = self.playback_target {
                        super::PlaybackStorage::new((sequence.width, sequence.height), target)?;
                    }
                    let changed = self.sequence.as_ref().is_some_and(|old| {
                        (old.width, old.height) != (sequence.width, sequence.height)
                    });
                    self.sequence = Some(sequence);
                    // Encoders repeat sequence headers at open GOP boundaries.
                    // Their leading B pictures still refer to the preceding GOP.
                    if changed {
                        self.timeline.next_gop();
                        self.past = None;
                        if let Some(frame) = self.flush() {
                            return Ok(Some(frame));
                        }
                    }
                }
                0 => {
                    let sequence = self
                        .sequence
                        .as_ref()
                        .ok_or_else(|| invalid("picture has no sequence header"))?;
                    let picture = self.timeline.picture(&unit, sequence.rate)?;
                    let mut frame = sequence.frame(&picture, unit.offset)?;
                    frame.damaged = self.pending_damage;
                    // B pictures use a lost reference until the next one.
                    self.pending_damage &= picture.kind == 3;
                    frame.timing = self.timeline.timing(&picture, sequence.rate, unit.clock)?;
                    let mut slices = 0;
                    let mut work = 0;
                    loop {
                        let unit = match self.units.next() {
                            Ok(Some(unit)) => unit,
                            Ok(None) => break,
                            Err(error)
                                if error.kind() == io::ErrorKind::InvalidData
                                    && !self.units.source_failed =>
                            {
                                frame.damaged = true;
                                continue;
                            }
                            Err(error) => {
                                self.terminal = Some(error);
                                break;
                            }
                        };
                        self.progress += 1;
                        match unit.code {
                            1..=0xaf => {
                                slices += 1;
                                let result = decode_slice(
                                    sequence,
                                    &picture,
                                    &unit,
                                    &mut frame,
                                    &mut work,
                                    self.past.as_deref(),
                                    self.future.as_deref(),
                                );
                                if let Err(error) = result {
                                    frame.damaged = true;
                                    self.diagnostics.record(
                                        MovieStream::Video,
                                        unit.offset,
                                        FailureClass::Recoverable,
                                        error,
                                    );
                                }
                            }
                            0xb2 => {}
                            0xb5 if slices == 0 && !self.mpeg1 => {
                                return Err(io::Error::new(
                                    io::ErrorKind::Unsupported,
                                    "MPEG-2 video extensions are not decoded",
                                ));
                            }
                            0xb5 => {
                                frame.damaged = true;
                                self.diagnostics.record(
                                    MovieStream::Video,
                                    unit.offset,
                                    FailureClass::Recoverable,
                                    "unexpected video start code",
                                );
                            }
                            _ => {
                                self.pending = Some(unit);
                                break;
                            }
                        }
                    }
                    self.mpeg1 |= slices != 0;
                    if slices == 0 {
                        frame.damaged = true;
                        self.diagnostics.record(
                            MovieStream::Video,
                            frame.offset,
                            FailureClass::Recoverable,
                            "picture has no slices",
                        );
                    }
                    let reference = if picture.kind == 3 {
                        self.past.as_deref().or(self.future.as_deref())
                    } else {
                        self.future.as_deref()
                    };
                    conceal(&mut frame, reference);
                    let frame = Arc::new(frame);
                    if picture.kind == 3
                        && !self.shown
                        && let Some(future) = &self.future
                        && future.timing.pts < frame.timing.pts
                    {
                        // The reference after this picture was lost.
                        self.shown = true;
                        self.ready = Some(frame);
                        return Ok(Some(future.clone()));
                    }
                    if picture.kind == 3 || picture.kind == 4 {
                        return Ok(Some(frame));
                    }
                    let output = self.future.replace(frame);
                    self.past = output.clone();
                    if !std::mem::take(&mut self.shown) && output.is_some() {
                        return Ok(output);
                    }
                }
                0xb7 => {
                    self.past = None;
                    self.timeline.next_gop();
                    if let Some(frame) = self.flush() {
                        return Ok(Some(frame));
                    }
                }
                0xb8 => {
                    self.timeline.next_gop();
                }
                0xb2 => {}
                _ => {
                    self.pending_damage = true;
                    self.diagnostics.record(
                        MovieStream::Video,
                        unit.offset,
                        FailureClass::Recoverable,
                        "unexpected video start code",
                    );
                }
            }
        }
    }
}

impl<R: Read + Seek> MpegVideo<R> {
    pub fn rewind(&mut self) -> io::Result<()> {
        self.units.reader.seek(SeekFrom::Start(0))?;
        self.units.position = 0;
        self.units.start = 0;
        self.units.pending = None;
        self.units.eof = false;
        self.units.deferred = None;
        self.units.source_failed = false;
        self.pending = None;
        self.sequence = None;
        self.past = None;
        self.future = None;
        self.shown = false;
        self.ready = None;
        self.mpeg1 = false;
        self.finished = false;
        self.start_at(self.start);
        self.terminal = None;
        self.pending_damage = false;
        self.progress = 0;
        Ok(())
    }
}

impl<R: Read + Seek> MpegVideo<ElementaryStream<R>> {
    pub fn from_program_stream(source: R, stream: u8) -> Self {
        let mut decoder = Self::new(ElementaryStream::new(source, PacketKind::Video(stream)));
        decoder.units.clock = Some(ElementaryStream::clock);
        decoder
    }
    pub(super) fn first_stream(source: R) -> Self {
        let mut result = Self::new(ElementaryStream::first(source, true));
        result.units.clock = Some(ElementaryStream::clock);
        result
    }

    pub(super) fn select(&mut self, stream: u8) {
        self.units
            .reader
            .get_mut()
            .select(PacketKind::Video(stream));
    }

    pub(super) fn diagnostics(&mut self, diagnostics: Diagnostics) {
        self.units.reader.get_mut().diagnostics(diagnostics.clone());
        self.diagnostics = diagnostics;
    }
    pub(super) fn source_mut(&mut self) -> &mut R {
        self.units.reader.get_mut().source_mut()
    }
}

impl MpegVideo<PacketReader> {
    pub(super) fn from_packets(input: PacketReader, diagnostics: Diagnostics) -> Self {
        let mut result = Self::new(input);
        result.units.clock = Some(PacketReader::clock);
        result.diagnostics = diagnostics;
        result
    }
}

impl<R: Read> MpegVideo<R> {
    /// The time of the first picture unless the file states it. Applies to a
    /// decoder that has not read yet.
    pub(super) fn start_at(&mut self, start: MediaTime) {
        self.start = start;
        self.timeline = PictureClock {
            base: start,
            ..PictureClock::default()
        };
    }

    pub(super) fn scan_headers(
        &mut self,
        full: bool,
        ready: &AtomicBool,
    ) -> io::Result<Option<StreamInfo<VideoFormat>>> {
        let mut info: Option<StreamInfo<VideoFormat>> = None;
        loop {
            let result = self.scan_unit(&mut info);
            ready.fetch_or(info.is_some(), Ordering::Release);
            match result {
                Ok(false) => break,
                Ok(true) if !full && info.as_ref().is_some_and(StreamInfo::located) => break,
                Ok(true) => {}
                Err(error) => {
                    let class = if error.kind() == io::ErrorKind::InvalidData
                        && !self.units.source_failed
                    {
                        FailureClass::Recoverable
                    } else {
                        FailureClass::Fatal
                    };
                    self.diagnostics
                        .record(MovieStream::Video, self.units.start, class, &error);
                    if class == FailureClass::Fatal {
                        if error.kind() == io::ErrorKind::Unsupported {
                            return Err(error);
                        }
                        break;
                    }
                }
            }
        }
        Ok(info)
    }

    fn scan_unit(&mut self, info: &mut Option<StreamInfo<VideoFormat>>) -> io::Result<bool> {
        if let Some(unit) = self.units.next()? {
            match unit.code {
                0xb3 => {
                    let next = Sequence::parse(&unit.data)?;
                    if self
                        .sequence
                        .as_ref()
                        .is_some_and(|s| (s.width, s.height) != (next.width, next.height))
                    {
                        self.timeline.next_gop();
                    }
                    self.sequence = Some(next);
                }
                0 => {
                    let sequence = self
                        .sequence
                        .as_ref()
                        .ok_or_else(|| invalid("picture has no sequence header"))?;
                    let picture = self.timeline.picture(&unit, sequence.rate)?;
                    let timing = self.timeline.timing(&picture, sequence.rate, unit.clock)?;
                    let end = add_frames(timing.pts, 1, sequence.rate)?;
                    if let Some(info) = info {
                        info.unit(timing.pts, end, self.timeline.lead)?;
                    } else {
                        let format = VideoFormat::mpeg(
                            sequence.width,
                            sequence.height,
                            sequence.aspect,
                            sequence.rate,
                        )?;
                        *info = Some(StreamInfo::new(format, timing.pts, end, self.timeline.lead));
                    }
                }
                0xb7 | 0xb8 => self.timeline.next_gop(),
                0xb5 if info.is_none() && self.sequence.is_some() => {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "MPEG-2 video extensions are not decoded",
                    ));
                }
                0xb5 => return Err(invalid("unexpected video start code")),
                _ => {}
            }
        } else {
            return Ok(false);
        }
        Ok(true)
    }
}

pub(super) fn add_frames(time: MediaTime, frames: i64, code: u8) -> io::Result<MediaTime> {
    let (numerator, denominator) = frame_rate(code)?;
    time.add_units(frames * i64::from(denominator), u64::from(numerator))
}

struct SliceState {
    quant: i32,
    dc: [i32; 3],
    motion: [[i32; 2]; 2],
    directions: u8,
}

fn decode_slice(
    sequence: &Sequence,
    picture: &Picture,
    unit: &Unit,
    frame: &mut VideoFrame,
    work: &mut usize,
    past: Option<&VideoFrame>,
    future: Option<&VideoFrame>,
) -> io::Result<()> {
    let mut bits = Bits::new(&unit.data);
    let quant = bits.read(5)? as i32;
    if quant == 0 {
        return Err(invalid("zero slice quantizer"));
    }
    while bits.read(1)? != 0 {
        bits.read(8)?;
    }
    let mut state = SliceState {
        quant,
        dc: [128; 3],
        motion: [[0; 2]; 2],
        directions: 0,
    };
    let columns = frame.stride / 16;
    let total = columns * (frame.height as usize).div_ceil(16);
    let mut address = (usize::from(unit.code) - 1) * columns;
    let mut first = true;
    let mut written = false;
    while bits.remaining() != 0 {
        if bits.peek(bits.remaining().min(23) as u8)? == 0 && bits.zero_tail() {
            break;
        }
        let mut increment = 0_usize;
        loop {
            let value = bits.vlc(&tables::ADDRESS)?;
            if value == 0 {
                continue;
            }
            if value == 34 {
                increment += 33;
            } else {
                increment += value as usize;
                break;
            }
            if increment > total {
                return Err(invalid("macroblock increment exceeds picture"));
            }
        }
        if !first {
            address += 1;
        }
        let target = address
            .checked_add(increment - 1)
            .filter(|&n| n < total)
            .ok_or_else(|| invalid("macroblock address exceeds picture"))?;
        // Slices do not overlap in a valid picture. A damaged one can run into
        // the next, which then decodes again; more than that is not a picture.
        *work += if first { 1 } else { target - address + 1 };
        if *work > 4 * total {
            return Err(invalid("overlapping slices"));
        }
        if !first {
            for skipped in address..target {
                if picture.kind == 1 || picture.kind == 4 {
                    return Err(invalid("skipped intra macroblock"));
                }
                state.dc = [128; 3];
                if picture.kind == 2 {
                    state.motion[0] = [0; 2];
                    state.directions = 8;
                }
                predict(frame, skipped, picture, &state, past, future)?;
                frame.covered[skipped] = true;
            }
        }
        address = target;
        first = false;
        frame.covered[address] = false;
        let flags = match picture.kind {
            1 => bits.vlc(&tables::INTRA)? as u8,
            2 => bits.vlc(&tables::PREDICTED)? as u8,
            3 => bits.vlc(&tables::BIDIRECTIONAL)? as u8,
            4 => {
                if bits.read(1)? != 1 {
                    return Err(invalid("invalid D macroblock type"));
                }
                1
            }
            _ => unreachable!(),
        };
        if flags & 16 != 0 {
            state.quant = bits.read(5)? as i32;
            if state.quant == 0 {
                return Err(invalid("zero macroblock quantizer"));
            }
        }
        let intra = flags & 1 != 0;
        if intra {
            state.motion = [[0; 2]; 2];
            state.directions = 0;
        } else {
            state.dc = [128; 3];
            state.directions = flags & 12;
            for direction in 0..2 {
                if flags & (8 >> direction) != 0 {
                    for coordinate in &mut state.motion[direction] {
                        *coordinate =
                            motion_component(&mut bits, *coordinate, picture.residual[direction])?;
                    }
                }
            }
            if picture.kind == 2 && flags & 8 == 0 {
                state.motion[0] = [0; 2];
                state.directions = 8;
            }
            predict(frame, address, picture, &state, past, future)?;
        }
        let pattern = if flags & 2 != 0 {
            bits.vlc(&tables::PATTERN)? as u8
        } else if intra {
            63
        } else {
            0
        };
        for block in 0..6 {
            if pattern & (32 >> block) != 0 {
                let coefficients = decode_block(
                    &mut bits,
                    &mut state,
                    sequence,
                    block,
                    intra,
                    picture.kind == 4,
                )?;
                write_block(frame, address, block, &inverse_dct(&coefficients), intra);
            }
        }
        if picture.kind == 4 && bits.read(1)? != 1 {
            return Err(invalid("invalid D macroblock marker"));
        }
        frame.covered[address] = true;
        written = true;
    }
    if !written {
        return Err(invalid("empty slice"));
    }
    Ok(())
}

fn motion_component(bits: &mut Bits<'_>, previous: i32, residual: u8) -> io::Result<i32> {
    let code = i32::from(bits.vlc(&tables::MOTION)?);
    let difference = if code == 0 {
        0
    } else {
        let magnitude = ((code.abs() - 1) << residual) + bits.read(residual)? as i32 + 1;
        if code < 0 { -magnitude } else { magnitude }
    };
    let limit = 16 << residual;
    Ok((previous + difference + limit).rem_euclid(limit * 2) - limit)
}

fn decode_block(
    bits: &mut Bits<'_>,
    state: &mut SliceState,
    sequence: &Sequence,
    block: usize,
    intra: bool,
    dc_only: bool,
) -> io::Result<[i16; 64]> {
    let mut output = [0; 64];
    let mut index = if intra { 0_i32 } else { -1 };
    if intra {
        let plane = if block < 4 { 0 } else { block - 3 };
        let size = bits.vlc(if plane == 0 {
            &tables::DC_LUMA
        } else {
            &tables::DC_CHROMA
        })? as u8;
        let raw = bits.read(size)? as i32;
        let difference = if size == 0 || raw & (1 << (size - 1)) != 0 {
            raw
        } else {
            raw + 1 - (1 << size)
        };
        state.dc[plane] += difference;
        let value = state.dc[plane] * 8;
        if !(-2048..=2047).contains(&value) {
            return Err(invalid("intra DC predictor overflow"));
        }
        output[0] = value as i16;
        if dc_only {
            return Ok(output);
        }
    }
    loop {
        let (run, level) = if !intra && index == -1 && bits.peek(1)? != 0 {
            bits.read(1)?;
            (0, if bits.read(1)? == 0 { 1 } else { -1 })
        } else {
            let code = bits.vlc(&tables::AC)?;
            if code == -1 {
                break;
            }
            if code == -2 {
                let run = bits.read(6)? as i32;
                let raw = bits.read(8)?;
                let level = match raw {
                    0 => bits.read(8)? as i32,
                    128 => bits.read(8)? as i32 - 256,
                    _ => i32::from(raw as i8),
                };
                if level == 0 || level == -256 {
                    return Err(invalid("invalid escaped coefficient"));
                }
                (run, level)
            } else {
                let sign = if bits.read(1)? == 0 { 1 } else { -1 };
                (i32::from(code) >> 6, (i32::from(code) & 63) * sign)
            }
        };
        index += run + 1;
        if index >= 64 {
            return Err(invalid("coefficient run exceeds block"));
        }
        let position = ZIGZAG[index as usize];
        let matrix = if intra {
            sequence.intra[position]
        } else {
            sequence.non_intra[position]
        };
        let magnitude = if intra {
            level.abs() * state.quant * i32::from(matrix) / 8
        } else {
            (2 * level.abs() + 1) * state.quant * i32::from(matrix) / 16
        };
        let magnitude = if magnitude == 0 {
            0
        } else {
            (magnitude - 1) | 1
        };
        output[position] = (magnitude * level.signum()).clamp(-2048, 2047) as i16;
    }
    Ok(output)
}

fn write_block(
    frame: &mut VideoFrame,
    address: usize,
    block: usize,
    values: &[i16; 64],
    intra: bool,
) {
    let mb_x = address % (frame.stride / 16);
    let mb_y = address / (frame.stride / 16);
    let (plane, stride, x, y) = match block {
        0..=3 => (
            &mut frame.y,
            frame.stride,
            mb_x * 16 + (block & 1) * 8,
            mb_y * 16 + (block >> 1) * 8,
        ),
        4 => (&mut frame.cb, frame.chroma_stride, mb_x * 8, mb_y * 8),
        _ => (&mut frame.cr, frame.chroma_stride, mb_x * 8, mb_y * 8),
    };
    for row in 0..8 {
        for col in 0..8 {
            let index = (y + row) * stride + x + col;
            let prediction = if intra { 0 } else { i32::from(plane[index]) };
            plane[index] = (prediction + i32::from(values[row * 8 + col])).clamp(0, 255) as u8;
        }
    }
}

fn predict(
    frame: &mut VideoFrame,
    address: usize,
    picture: &Picture,
    state: &SliceState,
    past: Option<&VideoFrame>,
    future: Option<&VideoFrame>,
) -> io::Result<()> {
    if state.directions == 0 {
        return Err(invalid("skipped B macroblock has no previous prediction"));
    }
    let columns = frame.stride / 16;
    let mb_x = address % columns;
    let mb_y = address / columns;
    let mut count = 0;
    for direction in 0..2 {
        if state.directions & (8 >> direction) == 0 {
            continue;
        }
        let source = if direction == 0 && picture.kind == 3 {
            past
        } else {
            future
        }
        .ok_or_else(|| invalid("picture has no motion reference"))?;
        if (source.width, source.height) != (frame.width, frame.height) {
            return Err(invalid("reference dimensions changed"));
        }
        frame.damaged |= source.damaged;
        let factor = if picture.full[direction] { 2 } else { 1 };
        let mv = state.motion[direction].map(|value| value * factor);
        for plane in 0..3 {
            let (input, output, stride, size) = if plane == 0 {
                (&source.y, &mut frame.y, frame.stride, 16)
            } else {
                (
                    if plane == 1 { &source.cb } else { &source.cr },
                    if plane == 1 {
                        &mut frame.cb
                    } else {
                        &mut frame.cr
                    },
                    frame.chroma_stride,
                    8,
                )
            };
            let mv = if plane == 0 {
                mv
            } else {
                mv.map(|value| value / 2)
            };
            predict_plane(
                input,
                output,
                stride,
                [mb_x * size, mb_y * size, size],
                mv,
                count != 0,
            );
        }
        count += 1;
    }
    Ok(())
}

fn conceal(frame: &mut VideoFrame, reference: Option<&VideoFrame>) {
    let reference =
        reference.filter(|source| (source.width, source.height) == (frame.width, frame.height));
    let columns = frame.stride / 16;
    for address in 0..frame.covered.len() {
        if frame.covered[address] {
            continue;
        }
        frame.damaged = true;
        for plane in 0..3 {
            let (output, input, stride, size) = match plane {
                0 => (
                    &mut frame.y,
                    reference.map(|f| f.y.as_slice()),
                    frame.stride,
                    16,
                ),
                1 => (
                    &mut frame.cb,
                    reference.map(|f| f.cb.as_slice()),
                    frame.chroma_stride,
                    8,
                ),
                _ => (
                    &mut frame.cr,
                    reference.map(|f| f.cr.as_slice()),
                    frame.chroma_stride,
                    8,
                ),
            };
            let x = (address % columns) * size;
            let y = (address / columns) * size;
            for row in 0..size {
                let offset = (y + row) * stride + x;
                let destination = &mut output[offset..][..size];
                if let Some(input) = input {
                    destination.copy_from_slice(&input[offset..][..size]);
                } else {
                    destination.fill(128);
                }
            }
        }
    }
}

fn predict_plane(
    input: &[u8],
    output: &mut [u8],
    stride: usize,
    [x, y, size]: [usize; 3],
    mv: [i32; 2],
    average: bool,
) {
    let sx = x as i32 + (mv[0] >> 1);
    let sy = y as i32 + (mv[1] >> 1);
    let fx = (mv[0] & 1) as usize;
    let fy = (mv[1] & 1) as usize;
    let height = input.len() / stride;
    if sx >= 0 && sy >= 0 && sx as usize + size + fx <= stride && sy as usize + size + fy <= height
    {
        for row in 0..size {
            let offset = (sy as usize + row) * stride + sx as usize;
            let top = &input[offset..][..size + fx];
            let bottom = &input[offset + fy * stride..][..size + fx];
            let destination = &mut output[(y + row) * stride + x..][..size];
            if fx == 0 && fy == 0 {
                if average {
                    for (out, &sample) in destination.iter_mut().zip(top) {
                        *out = ((u16::from(*out) + u16::from(sample) + 1) >> 1) as u8;
                    }
                } else {
                    destination.copy_from_slice(top);
                }
                continue;
            }
            let mut samples = [0; 16];
            match (fx, fy) {
                (1, 0) => {
                    for (out, pair) in samples[..size].iter_mut().zip(top.windows(2)) {
                        *out = ((u16::from(pair[0]) + u16::from(pair[1]) + 1) >> 1) as u8;
                    }
                }
                (0, 1) => {
                    for ((out, &a), &b) in samples[..size].iter_mut().zip(top).zip(bottom) {
                        *out = ((u16::from(a) + u16::from(b) + 1) >> 1) as u8;
                    }
                }
                _ => {
                    for ((out, a), b) in samples[..size]
                        .iter_mut()
                        .zip(top.windows(2))
                        .zip(bottom.windows(2))
                    {
                        *out = ((u16::from(a[0])
                            + u16::from(a[1])
                            + u16::from(b[0])
                            + u16::from(b[1])
                            + 2)
                            >> 2) as u8;
                    }
                }
            }
            if average {
                for (out, &sample) in destination.iter_mut().zip(&samples[..size]) {
                    *out = ((u16::from(*out) + u16::from(sample) + 1) >> 1) as u8;
                }
            } else {
                destination.copy_from_slice(&samples[..size]);
            }
        }
        return;
    }
    for row in 0..size {
        for col in 0..size {
            let px = sx + col as i32;
            let py = sy + row as i32;
            let at = |x: i32, y: i32| {
                u32::from(
                    input[y.clamp(0, height as i32 - 1) as usize * stride
                        + x.clamp(0, stride as i32 - 1) as usize],
                )
            };
            let sample = match (fx, fy) {
                (0, 0) => at(px, py),
                (1, 0) => (at(px, py) + at(px + 1, py) + 1) >> 1,
                (0, 1) => (at(px, py) + at(px, py + 1) + 1) >> 1,
                _ => (at(px, py) + at(px + 1, py) + at(px, py + 1) + at(px + 1, py + 1) + 2) >> 2,
            };
            let out = &mut output[(y + row) * stride + x + col];
            *out = if average {
                ((u32::from(*out) + sample + 1) >> 1) as u8
            } else {
                sample as u8
            };
        }
    }
}
