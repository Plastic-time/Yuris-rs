use std::collections::VecDeque;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use super::bits::{Bits, invalid};
use super::elementary::{ClockReader, PacketReader};
use super::metadata::StreamInfo;
use super::tables::ANALYSIS_WINDOW_Q21;
use super::{
    AudioFormat, DecodeError, ElementaryStream, FailureClass, FrameTiming, MediaTime, PacketKind,
    TimestampOrigin,
};
use super::{MovieStream, diagnostics::Diagnostics};

#[cfg(test)]
mod tests;

const BITRATES: [u32; 16] = [
    0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 0,
];
// CD ISO/IEC 11172-3, Tables 3-B.2a-d and 3-B.4. The 48 kHz rows also
// match ETSI EN 300 401 V1.4.1, Tables 13, 14 and 17. Zero means no data.
// https://courses.e-ce.uth.gr/CE401/tree_menu/tutorials/MPEG1/MPEG1_3.PDF
const HIGH_FIRST: [u32; 16] = [
    0, 3, 7, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383, 32767, 65535,
];
const HIGH_MIDDLE: [u32; 16] = [
    0, 3, 5, 7, 9, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 65535,
];
const HIGH_THREE: [u32; 8] = [0, 3, 5, 7, 9, 15, 31, 65535];
const HIGH_TWO: [u32; 4] = [0, 3, 5, 65535];
const LOW_FIRST: [u32; 16] = [
    0, 3, 5, 9, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383, 32767,
];
const LOW_THREE: [u32; 8] = [0, 3, 5, 9, 15, 31, 63, 127];

#[derive(Debug)]
pub struct AudioBlock {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
    pub offset: u64,
    pub timing: FrameTiming,
    pub damaged: bool,
}

struct Header {
    word: u32,
    rate: u32,
    channels: usize,
    bound: usize,
    limit: usize,
    high: bool,
    bytes: usize,
    crc: bool,
}

struct Frame {
    header: Header,
    offset: u64,
    timing: FrameTiming,
    data: Vec<u8>,
}

impl Header {
    fn parse(word: u32) -> io::Result<Self> {
        let version = (word >> 19) & 3;
        let rate_index = (word >> 10) & 3;
        let bitrate = BITRATES[((word >> 12) & 15) as usize];
        if version != 3 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "low-sampling-rate MPEG Layer II is not decoded",
            ));
        }
        if bitrate == 0 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "free-format Layer II is not decoded",
            ));
        }
        let rate = match rate_index {
            0 => 44_100,
            1 => 48_000,
            2 => 32_000,
            _ => return Err(invalid("reserved audio sample rate")),
        };
        let mode = (word >> 6) & 3;
        let channels = if mode == 3 { 1 } else { 2 };
        let per_channel = bitrate / channels as u32;
        let high = per_channel >= 56;
        let limit = if high {
            if rate != 48_000 && per_channel >= 96 {
                30
            } else {
                27
            }
        } else if rate == 32_000 {
            12
        } else {
            8
        };
        let bound = if mode == 1 {
            ((((word >> 4) & 3) + 1) * 4) as usize
        } else {
            limit
        };
        Ok(Self {
            word,
            rate,
            channels,
            bound: bound.min(limit),
            limit,
            high,
            bytes: (144_000 * bitrate / rate + ((word >> 9) & 1)) as usize,
            crc: word & (1 << 16) == 0,
        })
    }

    fn allocation(&self, band: usize) -> &[u32] {
        if self.high {
            match band {
                0..=2 => &HIGH_FIRST,
                3..=10 => &HIGH_MIDDLE,
                11..=22 => &HIGH_THREE,
                _ => &HIGH_TWO,
            }
        } else if band < 2 {
            &LOW_FIRST
        } else {
            &LOW_THREE
        }
    }
}

/// MPEG-1 Layer II elementary-audio decoder. Input and synthesis storage are
/// bounded independently of duration. It never opens a sound output device.
pub struct Mp2Audio<R> {
    reader: BufReader<R>,
    input: VecDeque<u8>,
    position: u64,
    eof: bool,
    source_error: Option<io::Error>,
    finished: bool,
    synced: bool,
    clock: Option<ClockReader<R>>,
    retain: Option<fn(&mut R, u64)>,
    next_time: MediaTime,
    start: MediaTime,
    lead: Option<MediaTime>,
    history: [[f64; 1024]; 2],
    channels: usize,
    diagnostics: Diagnostics,
    scan_only: bool,
    /// The byte after the last frame. A frame found later leaves a gap.
    expected: Option<u64>,
    last_word: u32,
    last_size: usize,
    last_rate: u32,
    resync_error: bool,
}

impl<R: Read> Mp2Audio<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader: BufReader::with_capacity(16 * 1024, reader),
            input: VecDeque::with_capacity(4096),
            position: 0,
            eof: false,
            source_error: None,
            finished: false,
            synced: false,
            clock: None,
            retain: None,
            next_time: MediaTime::default(),
            start: MediaTime::default(),
            lead: None,
            history: [[0.0; 1024]; 2],
            channels: 0,
            diagnostics: Diagnostics::default(),
            scan_only: false,
            expected: None,
            last_word: 0,
            last_size: 0,
            last_rate: 0,
            resync_error: false,
        }
    }

    fn fill(&mut self, count: usize) -> bool {
        debug_assert!(count <= 4096);
        while self.input.len() < count && !self.eof {
            if let Some(retain) = self.retain {
                retain(self.reader.get_mut(), self.position);
            }
            let mut bytes = [0; 1024];
            let count = bytes.len().min(count - self.input.len());
            match self.reader.read(&mut bytes[..count]) {
                Ok(0) => self.eof = true,
                Ok(count) => self.input.extend(&bytes[..count]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    self.source_error = Some(error);
                    self.eof = true;
                }
            }
        }
        self.input.len() >= count
    }

    fn consume(&mut self, count: usize) {
        self.input.drain(..count);
        self.position += count as u64;
    }

    fn word(&self, offset: usize) -> u32 {
        u32::from_be_bytes(std::array::from_fn(|i| self.input[offset + i]))
    }

    /// Skip a byte that begins no usable frame.
    fn skip(&mut self) -> io::Result<()> {
        if self.expected == Some(self.position) {
            // It can still carry the time of the packet it starts.
            self.timing(self.position)?;
        }
        self.synced = false;
        self.consume(1);
        Ok(())
    }

    fn timing(&mut self, offset: u64) -> io::Result<FrameTiming> {
        let clock = self
            .clock
            .and_then(|clock| clock(self.reader.get_mut(), offset, true));
        let timing = FrameTiming::new(clock, self.next_time);
        if self.lead.is_none() && timing.origin == TimestampOrigin::File {
            self.lead = Some(timing.pts.checked_sub(self.next_time)?);
        }
        self.next_time = timing.pts;
        Ok(timing)
    }

    /// The size of an ID3v2 tag at the current position. Anything else that
    /// spells ID3 is data: a tag is followed by a frame or the end.
    fn id3(&mut self) -> Option<usize> {
        if !(0..3).all(|i| self.input[i] == b"ID3"[i])
            || !self.fill(10)
            || !(2..=4).contains(&self.input[3])
            || (6..10).any(|i| self.input[i] & 128 != 0)
        {
            return None;
        }
        let mut size = 10 + (6..10).fold(0, |n, i| (n << 7) | usize::from(self.input[i]));
        if self.input[3] == 4 && self.input[5] & 16 != 0 {
            size += 10;
        }
        // Larger tags are searched for the next frame like any other bytes.
        if size > 4092 {
            return None;
        }
        let follows = if self.fill(size + 4) {
            audio_header(self.word(size))
        } else {
            self.input.len() == size
        };
        follows.then_some(size)
    }

    fn frame(&mut self) -> io::Result<Option<Frame>> {
        let mut unsupported = None;
        let mut truncated = false;
        while self.fill(4) {
            if let Some(size) = self.id3() {
                // A tag between frames takes no presentation time.
                if self.expected == Some(self.position) {
                    self.expected = Some(self.position + size as u64);
                }
                self.consume(size);
                self.synced = false;
                continue;
            }
            let word = self.word(0);
            if !audio_header(word) {
                self.skip()?;
                continue;
            }
            if (word >> 19) & 3 != 3 || (word >> 12) & 15 == 0 {
                let message = if (word >> 19) & 3 != 3 {
                    "low-sampling-rate MPEG Layer II is not decoded"
                } else {
                    "free-format Layer II is not decoded"
                };
                unsupported = Some(message);
                let confirmed = if (word >> 12) & 15 == 0 {
                    // Free-format has no declared size. Confirm a second matching
                    // header within the largest MPEG-1 Layer II frame domain.
                    self.fill(2052);
                    (4..self.input.len().saturating_sub(3)).any(|i| {
                        let next = self.word(i);
                        audio_header(next) && (next >> 12) & 15 == 0 && same_audio_kind(word, next)
                    })
                } else {
                    let bytes = lsf_frame_bytes(word);
                    self.fill(bytes + 4)
                        && audio_header(self.word(bytes))
                        && same_audio_kind(word, self.word(bytes))
                };
                if confirmed {
                    return Err(io::Error::new(io::ErrorKind::Unsupported, message));
                }
                self.skip()?;
                continue;
            }
            let header = Header::parse(word)?;
            let complete = self.fill(header.bytes + 4);
            let valid_next = complete && audio_header(self.word(header.bytes));
            let ends_stream = self.eof && self.input.len() == header.bytes;
            // One damaged header bit can change its kind or its length.
            let unlike = word & 0x000d_0c00 != self.last_word & 0x000d_0c00
                || header.bytes.abs_diff(self.last_size) > 1;
            let doubtful = if self.synced {
                unlike && !ends_stream
            } else {
                !self.eof
            };
            if !valid_next && doubtful {
                self.skip()?;
                continue;
            }
            if self.input.len() < header.bytes {
                if self.synced {
                    return Err(self.source_error.take().unwrap_or_else(|| {
                        io::Error::new(io::ErrorKind::UnexpectedEof, "truncated Layer II frame")
                    }));
                }
                truncated = true;
                self.skip()?;
                continue;
            }
            let offset = self.position;
            if let Some(start) = self.expected.filter(|&end| end < offset) {
                self.expected = Some(offset);
                let lost = (offset - start)
                    .div_ceil(self.last_size.max(1) as u64)
                    .max(1);
                self.next_time = self
                    .next_time
                    .add_units((lost * 1152) as i64, u64::from(self.last_rate))?;
                self.resync_error = true;
                self.history = [[0.0; 1024]; 2];
                self.diagnostics.record(
                    MovieStream::Audio,
                    start,
                    FailureClass::Recoverable,
                    "lost Layer II frame header",
                );
                return Err(invalid(
                    "lost Layer II synchronization; presentation gap retained",
                ));
            }
            let timing = self.timing(offset)?;
            self.next_time = timing.pts.add_units(1152, u64::from(header.rate))?;
            let bytes = self
                .input
                .iter()
                .skip(4)
                .take(header.bytes - 4)
                .copied()
                .collect();
            self.consume(header.bytes);
            self.synced = true;
            self.expected = Some(self.position);
            self.last_word = word;
            self.last_size = header.bytes;
            self.last_rate = header.rate;
            return Ok(Some(Frame {
                header,
                offset,
                timing,
                data: bytes,
            }));
        }
        if let Some(error) = self.source_error.take() {
            return Err(error);
        }
        let end = self.position + self.input.len() as u64;
        if self.expected.is_some_and(|expected| expected < end) {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated Layer II frame header",
            ));
        }
        if truncated {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated Layer II frame",
            ));
        }
        if let Some(message) = unsupported {
            return Err(io::Error::new(io::ErrorKind::Unsupported, message));
        }
        Ok(None)
    }

    /// A recoverable error consumes a complete frame. A fatal error is returned
    /// once, after buffered complete frames; subsequent calls return None.
    pub fn next_block(&mut self) -> Result<Option<AudioBlock>, DecodeError> {
        if self.finished {
            return Ok(None);
        }
        let frame = match self.frame() {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                self.finished = true;
                return Ok(None);
            }
            Err(error) => {
                let class = if std::mem::take(&mut self.resync_error) {
                    FailureClass::Recoverable
                } else {
                    FailureClass::Fatal
                };
                self.finished = class == FailureClass::Fatal;
                self.diagnostics
                    .record(MovieStream::Audio, self.position, class, &error);
                return Err(DecodeError::new(class, error));
            }
        };
        match self.decode(&frame.header, frame.offset, frame.timing, &frame.data) {
            Ok(block) => Ok(Some(block)),
            Err(error) => {
                self.diagnostics.record(
                    MovieStream::Audio,
                    frame.offset,
                    FailureClass::Recoverable,
                    &error,
                );
                self.synced = false;
                self.history = [[0.0; 1024]; 2];
                Err(DecodeError::new(FailureClass::Recoverable, error))
            }
        }
    }

    fn decode(
        &mut self,
        header: &Header,
        offset: u64,
        timing: FrameTiming,
        bytes: &[u8],
    ) -> io::Result<AudioBlock> {
        let mut bits = Bits::new(bytes);
        let expected_crc = if header.crc {
            Some(bits.read(16)? as u16)
        } else {
            None
        };
        let start = bits.position();
        let mut allocation = [[0_u32; 32]; 2];
        let mut scfsi = [[0_u8; 32]; 2];
        let mut scales = [[[0.0_f64; 3]; 32]; 2];
        let mut damaged = false;
        for band in 0..header.limit {
            let table = header.allocation(band);
            let count = table.len().ilog2() as u8;
            for channel in allocation.iter_mut().take(if band < header.bound {
                header.channels
            } else {
                1
            }) {
                channel[band] = table[bits.read(count)? as usize];
            }
            if band >= header.bound {
                allocation[1][band] = allocation[0][band];
            }
        }
        for band in 0..header.limit {
            for channel in 0..header.channels {
                if allocation[channel][band] != 0 {
                    scfsi[channel][band] = bits.read(2)? as u8;
                }
            }
        }
        if let Some(expected) = expected_crc {
            let mut crc = 0xffff_u16;
            for shift in (0..16).rev() {
                crc_bit(&mut crc, ((header.word >> shift) & 1) as u8);
            }
            for index in start..bits.position() {
                crc_bit(&mut crc, (bytes[index / 8] >> (7 - index % 8)) & 1);
            }
            if crc != expected {
                return Err(invalid("Layer II CRC mismatch"));
            }
        }
        for band in 0..header.limit {
            for channel in 0..header.channels {
                if allocation[channel][band] == 0 {
                    continue;
                }
                let first = scale(&mut bits, &mut damaged)?;
                scales[channel][band] = match scfsi[channel][band] {
                    0 => [
                        first,
                        scale(&mut bits, &mut damaged)?,
                        scale(&mut bits, &mut damaged)?,
                    ],
                    1 => [first, first, scale(&mut bits, &mut damaged)?],
                    2 => [first; 3],
                    _ => {
                        let second = scale(&mut bits, &mut damaged)?;
                        [first, second, second]
                    }
                };
            }
        }
        if self.channels != header.channels {
            self.history = [[0.0; 1024]; 2];
            self.channels = header.channels;
        }
        let mut samples = if self.scan_only {
            Vec::new()
        } else {
            vec![0.0; 1152 * header.channels]
        };
        for granule in 0..12 {
            let mut subbands = [[[0.0; 32]; 3]; 2];
            for band in 0..header.limit {
                for channel in 0..if band < header.bound {
                    header.channels
                } else {
                    1
                } {
                    let values = triplet(&mut bits, allocation[channel][band], &mut damaged)?;
                    for index in 0..3 {
                        subbands[channel][index][band] =
                            values[index] * scales[channel][band][granule / 4];
                    }
                    if band >= header.bound && header.channels == 2 {
                        for index in 0..3 {
                            subbands[1][index][band] = values[index] * scales[1][band][granule / 4];
                        }
                    }
                }
            }
            for index in 0..3 {
                if self.scan_only {
                    continue;
                }
                for channel in 0..header.channels {
                    let output = synthesize(&mut self.history[channel], &subbands[channel][index]);
                    for (i, &sample) in output.iter().enumerate() {
                        samples[((granule * 3 + index) * 32 + i) * header.channels + channel] =
                            sample as f32;
                    }
                }
            }
        }
        Ok(AudioBlock {
            sample_rate: header.rate,
            channels: header.channels as u16,
            samples,
            offset,
            timing,
            damaged,
        })
    }
}

impl<R: Read + Seek> Mp2Audio<R> {
    pub fn rewind(&mut self) -> io::Result<()> {
        self.reader.seek(SeekFrom::Start(0))?;
        self.position = 0;
        self.input.clear();
        self.eof = false;
        self.source_error = None;
        self.finished = false;
        self.synced = false;
        self.start_at(self.start);
        self.history = [[0.0; 1024]; 2];
        self.channels = 0;
        self.expected = None;
        self.last_word = 0;
        self.last_size = 0;
        self.last_rate = 0;
        self.resync_error = false;
        Ok(())
    }
}

impl<R: Read + Seek> Mp2Audio<ElementaryStream<R>> {
    pub fn from_program_stream(source: R, stream: u8) -> Self {
        let mut input = ElementaryStream::new(source, PacketKind::Audio(stream));
        input.manual_retention();
        let mut decoder = Self::new(input);
        decoder.clock = Some(ElementaryStream::clock);
        decoder.retain = Some(ElementaryStream::retain_from);
        decoder
    }
    pub(super) fn first_stream(source: R) -> Self {
        let mut input = ElementaryStream::first(source, false);
        input.manual_retention();
        let mut result = Self::new(input);
        result.clock = Some(ElementaryStream::clock);
        result.retain = Some(ElementaryStream::retain_from);
        result
    }

    pub(super) fn select(&mut self, stream: u8) {
        self.reader.get_mut().select(PacketKind::Audio(stream));
    }

    pub(super) fn diagnostics(&mut self, diagnostics: Diagnostics) {
        self.reader.get_mut().diagnostics(diagnostics.clone());
        self.diagnostics = diagnostics;
    }
}

impl Mp2Audio<PacketReader> {
    pub(super) fn from_packets(mut input: PacketReader, diagnostics: Diagnostics) -> Self {
        input.manual_retention();
        let mut result = Self::new(input);
        result.clock = Some(PacketReader::clock);
        result.retain = Some(PacketReader::retain_from);
        result.diagnostics = diagnostics;
        result
    }
}

impl<R: Read> Mp2Audio<R> {
    /// The time of the first frame unless the file states it. Applies to a
    /// decoder that has not read yet.
    pub(super) fn start_at(&mut self, start: MediaTime) {
        self.start = start;
        self.next_time = start;
        self.lead = None;
    }

    pub(super) fn scan_headers(
        &mut self,
        full: bool,
        ready: &AtomicBool,
    ) -> io::Result<Option<StreamInfo<AudioFormat>>> {
        self.scan_only = true;
        let mut info: Option<StreamInfo<AudioFormat>> = None;
        loop {
            let block = match self.next_block() {
                Ok(Some(block)) => block,
                Ok(None) => break,
                Err(error) if error.class == FailureClass::Recoverable => continue,
                Err(error) => {
                    if info.is_none() {
                        return Err(error.into());
                    }
                    break;
                }
            };
            if let Some(info) = &mut info {
                info.unit(block.timing.pts, self.next_time, self.lead)?;
            } else {
                let format = AudioFormat {
                    sample_rate: block.sample_rate,
                    channels: block.channels,
                };
                info = Some(StreamInfo::new(
                    format,
                    block.timing.pts,
                    self.next_time,
                    self.lead,
                ));
                ready.store(true, Ordering::Release);
            }
            if !full && info.as_ref().is_some_and(StreamInfo::located) {
                break;
            }
        }
        Ok(info)
    }
}

fn audio_header(word: u32) -> bool {
    word & 0xffe0_0000 == 0xffe0_0000
        && (word >> 17) & 3 == 2
        && (word >> 19) & 3 != 1
        && (word >> 12) & 15 != 15
        && (word >> 10) & 3 != 3
}

fn same_audio_kind(left: u32, right: u32) -> bool {
    (left ^ right) & 0xfffe_0c00 == 0
}

fn lsf_frame_bytes(word: u32) -> usize {
    // ETSI EN 300 401 V1.4.1, Table 15 (LSF bit-rate indices). These sizes
    // are used only to confirm an unsupported stream, never to decode it.
    let bitrate = [
        0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
    ][((word >> 12) & 15) as usize];
    let rate = [44100, 48000, 32000][((word >> 10) & 3) as usize]
        >> if (word >> 19) & 3 == 2 { 1 } else { 2 };
    (144000 * bitrate / rate + ((word >> 9) & 1)) as usize
}

fn crc_bit(crc: &mut u16, bit: u8) {
    let feedback = ((*crc >> 15) as u8) ^ bit;
    *crc <<= 1;
    if feedback & 1 != 0 {
        *crc ^= 0x8005;
    }
}

fn scale(bits: &mut Bits<'_>, damaged: &mut bool) -> io::Result<f64> {
    let index = bits.read(6)?;
    if index == 63 {
        // Table 3-B.1 leaves 63 undefined. Conceal only this subband;
        // do not throw away the other bands or the following frames.
        *damaged = true;
        return Ok(0.0);
    }
    Ok(2.0 * 2.0_f64.powf(-f64::from(index) / 3.0))
}

fn triplet(bits: &mut Bits<'_>, levels: u32, damaged: &mut bool) -> io::Result<[f64; 3]> {
    if levels == 0 {
        return Ok([0.0; 3]);
    }
    let grouped = matches!(levels, 3 | 5 | 9);
    let mut result = [0.0; 3];
    let width = if grouped {
        (levels.pow(3) - 1).ilog2() as u8 + 1
    } else {
        levels.ilog2() as u8 + 1
    };
    let mut group = if grouped { bits.read(width)? } else { 0 };
    if grouped && group >= levels.pow(3) {
        *damaged = true;
    }
    for (index, sample) in result.iter_mut().enumerate() {
        let code = if grouped {
            // Expand in radix levels. The final digit must not wrap for a
            // reserved code: preserve it and flag the block as damaged.
            let code = if index == 2 { group } else { group % levels };
            group /= levels;
            code
        } else {
            bits.read(width)?
        };
        if !grouped && code >= levels {
            return Err(invalid("invalid Layer II sample code"));
        }
        *sample = (2.0 * f64::from(code) - f64::from(levels - 1)) / f64::from(levels);
    }
    Ok(result)
}

fn synthesize(history: &mut [f64; 1024], subband: &[f64; 32]) -> [f64; 32] {
    static MATRIX: OnceLock<[[f64; 32]; 64]> = OnceLock::new();
    let matrix = MATRIX.get_or_init(|| {
        std::array::from_fn(|i| {
            std::array::from_fn(|k| {
                ((16 + i) as f64 * (2 * k + 1) as f64 * std::f64::consts::PI / 64.0).cos()
            })
        })
    });
    history.copy_within(..960, 64);
    for (sample, row) in history[..64].iter_mut().zip(matrix) {
        *sample = row.iter().zip(subband).map(|(a, b)| a * b).sum();
    }
    let mut output = [0.0; 32];
    for (j, sample) in output.iter_mut().enumerate() {
        for i in 0..8 {
            *sample += history[128 * i + j] * f64::from(ANALYSIS_WINDOW_Q21[64 * i + j]) / 65_536.0;
            *sample += history[128 * i + 96 + j] * f64::from(ANALYSIS_WINDOW_Q21[64 * i + 32 + j])
                / 65_536.0;
        }
    }
    output
}
