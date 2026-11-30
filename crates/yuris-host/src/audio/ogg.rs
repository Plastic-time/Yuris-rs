use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::OnceLock;

use super::{Audio, AudioInfo, allocated, u32le, vorbis};

pub(super) struct Packet<'a> {
    pub data: Cow<'a, [u8]>,
    pub granule: Option<i64>,
    pub eos: bool,
}

pub(super) const CHAINED_STREAM: &str = "streaming audio does not support chained Ogg streams";

/// A page/packet cursor. The only copied encoded data is a packet continued
/// across pages; ordinary packets borrow directly from the owned input.
#[derive(Clone)]
pub(super) struct Reader {
    cursor: usize,
    page: Option<Page>,
    serial: Option<u32>,
    sequence: u32,
    started: bool,
    ended: bool,
    continued: bool,
    pending: Vec<u8>,
    summed: usize,
    /// Continue after a gap, for lengths, instead of reporting it.
    resync: bool,
    gap: bool,
    granule: Option<i64>,
}

#[derive(Clone)]
struct Page {
    laces: usize,
    count: usize,
    index: usize,
    body: usize,
    last_complete: Option<usize>,
    granule: Option<i64>,
    eos: bool,
    unfinished: bool,
}

impl Reader {
    pub(super) fn new(bytes: &[u8]) -> Self {
        Self {
            cursor: 0,
            page: None,
            serial: None,
            sequence: 0,
            started: false,
            ended: false,
            continued: false,
            pending: Vec::new(),
            summed: bytes.len().saturating_mul(4),
            resync: false,
            gap: false,
            granule: None,
        }
    }

    pub(super) fn resync(&self) -> Self {
        let mut reader = self.clone();
        reader.resync = true;
        reader
    }

    /// The granule that the newest page with one states.
    pub(super) fn granule(&self) -> Option<i64> {
        self.granule
    }

    /// Whether pages were lost before the packet that was returned last.
    pub(super) fn take_gap(&mut self) -> bool {
        std::mem::take(&mut self.gap)
    }

    pub(super) fn resident_bytes(&self) -> usize {
        self.pending.capacity()
    }

    pub(super) fn next<'a>(&mut self, bytes: &'a [u8]) -> Result<Option<Packet<'a>>, String> {
        loop {
            // A length looks past the last page, for another stream.
            let over = self.ended && !self.resync;
            if self.page.is_none() && (over || !self.load_page(bytes)?) {
                self.pending.clear();
                return Ok(None);
            }
            let page = self.page.as_mut().ok_or("missing Ogg page")?;
            let start = page.body;
            while page.index < page.count {
                let index = page.index;
                let lace = bytes[page.laces + index];
                page.index += 1;
                page.body += usize::from(lace);
                self.continued = lace == 255;
                if self.continued {
                    continue;
                }
                let tail = &bytes[start..page.body];
                let data = if self.pending.is_empty() {
                    Cow::Borrowed(tail)
                } else {
                    append_packet(&mut self.pending, tail)?;
                    Cow::Owned(std::mem::take(&mut self.pending))
                };
                let last = page.last_complete == Some(index);
                return Ok(Some(Packet {
                    data,
                    granule: if last { page.granule } else { None },
                    eos: last && page.eos && !page.unfinished,
                }));
            }
            append_packet(&mut self.pending, &bytes[start..page.body])?;
            if page.eos {
                self.ended = true;
                self.pending.clear();
                self.continued = false;
            }
            self.page = None;
        }
    }

    fn load_page(&mut self, bytes: &[u8]) -> Result<bool, String> {
        while let Some(page) = next_page(bytes, &mut self.cursor, &mut self.summed)? {
            let start = self.cursor - page.len();
            match self.accept(page, start) {
                Err(error) if error != CHAINED_STREAM && self.resync => {}
                result => return result.map(|()| true),
            }
        }
        self.cursor = bytes.len();
        Ok(false)
    }

    fn accept(&mut self, page: &[u8], start: usize) -> Result<(), String> {
        let header = &page[..27];
        if header[4] != 0 {
            return Err("unknown Ogg page version".into());
        }
        let flags = header[5];
        let serial = u32le(header, 14)?;
        let sequence = u32le(header, 18)?;
        if flags & 2 != 0 {
            if flags & 1 != 0 || sequence != 0 {
                return Err("invalid Ogg beginning of stream".into());
            }
            if self.started {
                return Err(if self.ended && self.serial != Some(serial) {
                    CHAINED_STREAM.into()
                } else {
                    "invalid Ogg beginning of stream".into()
                });
            }
            self.serial = Some(serial);
            self.started = true;
        }
        let count = usize::from(header[26]);
        let laces = &page[27..27 + count];
        let mut index = 0;
        let joined = sequence == self.sequence && (flags & 1 != 0) == self.continued;
        if self.ended || self.serial != Some(serial) || !joined && !self.resync {
            return Err("discontinuous or multiplexed Ogg stream".into());
        }
        if !joined {
            self.gap = true;
            self.pending.clear();
            if flags & 1 != 0 {
                let whole = laces.iter().position(|&lace| lace < 255);
                index = whole.map_or(count, |last| last + 1);
            }
        }
        self.sequence = sequence.wrapping_add(1);
        let raw_granule =
            i64::from_le_bytes(header[6..14].try_into().map_err(|_| "Ogg granule width")?);
        let granule = (raw_granule != -1).then_some(raw_granule);
        self.granule = granule.or(self.granule);
        let skipped = laces[..index].iter().map(|&lace| usize::from(lace));
        self.page = Some(Page {
            laces: start + 27,
            count,
            index,
            body: start + 27 + count + skipped.sum::<usize>(),
            last_complete: laces.iter().rposition(|&lace| lace < 255),
            granule,
            eos: flags & 4 != 0,
            unfinished: laces.last() == Some(&255),
        });
        Ok(())
    }
}

fn append_packet(pending: &mut Vec<u8>, tail: &[u8]) -> Result<(), String> {
    if pending.len().saturating_add(tail.len()) > super::MAX_FILE_BYTES {
        return Err("Ogg packet exceeds the byte limit".into());
    }
    pending
        .try_reserve(tail.len())
        .map_err(|_| "Ogg packet allocation failed")?;
    pending.extend_from_slice(tail);
    Ok(())
}

fn packets(bytes: &[u8]) -> Result<Vec<Vec<Packet<'_>>>, String> {
    // Every completed packet needs at least one lacing byte. Account for the
    // descriptor representation as well as amortized Vec capacity.
    let budget = bytes
        .len()
        .saturating_mul(std::mem::size_of::<Packet<'_>>() * 2)
        .min(64 * 1024 * 1024);
    packets_with_budget(bytes, budget)
}

fn packets_with_budget(bytes: &[u8], mut budget: usize) -> Result<Vec<Vec<Packet<'_>>>, String> {
    let mut streams: Vec<Vec<Packet<'_>>> = Vec::new();
    let mut seen = HashSet::new();
    let mut serial = None;
    let mut sequence = 0u32;
    let mut pending = Vec::new();
    let mut continued = false;
    let mut cursor = 0usize;
    // Bytes outside pages are skipped. Each candidate page is summed once, so
    // bound the work that overlapping fake headers could cause.
    let mut summed = bytes.len().saturating_mul(4);
    while let Some(page) = next_page(bytes, &mut cursor, &mut summed)? {
        let header = &page[..27];
        if header[4] != 0 {
            return Err("unknown Ogg page version".into());
        }
        let flags = header[5];
        let page_serial = u32le(header, 14)?;
        let page_sequence = u32le(header, 18)?;
        if flags & 2 != 0 {
            if serial.is_some()
                || flags & 1 != 0
                || page_sequence != 0
                || seen.contains(&page_serial)
            {
                return Err("invalid Ogg beginning of stream".into());
            }
            let overhead = std::mem::size_of::<Vec<Packet<'_>>>()
                + std::mem::size_of::<usize>() * 3
                + std::mem::size_of::<Packet<'_>>() * 4;
            budget = budget
                .checked_sub(overhead)
                .ok_or("Ogg stream metadata exceeds allocation budget")?;
            seen.try_reserve(1)
                .map_err(|_| "Ogg serial allocation failed")?;
            seen.insert(page_serial);
            streams
                .try_reserve(1)
                .map_err(|_| "Ogg stream allocation failed")?;
            serial = Some(page_serial);
            sequence = 0;
            streams.push(Vec::new());
        }
        if serial != Some(page_serial) || page_sequence != sequence || (flags & 1 != 0) != continued
        {
            return Err("discontinuous or multiplexed Ogg stream".into());
        }
        sequence = sequence.wrapping_add(1);
        let count = usize::from(header[26]);
        let laces = &page[27..27 + count];
        let end = cursor;
        let table_end = end - page.len() + 27 + count;
        let raw_granule =
            i64::from_le_bytes(header[6..14].try_into().map_err(|_| "Ogg granule width")?);
        let granule = (raw_granule != -1).then_some(raw_granule);
        let stream = streams
            .last_mut()
            .ok_or("Ogg page precedes beginning of stream")?;
        let old_count = stream.len();
        let mut segment_start = table_end;
        let mut packet_start = segment_start;
        for &lace in laces {
            segment_start += usize::from(lace);
            if lace == 255 {
                continued = true;
                continue;
            }
            let data = if pending.is_empty() {
                Cow::Borrowed(&bytes[packet_start..segment_start])
            } else {
                let tail = &bytes[packet_start..segment_start];
                pending
                    .try_reserve(tail.len())
                    .map_err(|_| "Ogg packet allocation failed")?;
                pending.extend_from_slice(tail);
                Cow::Owned(std::mem::take(&mut pending))
            };
            budget = budget
                .checked_sub(std::mem::size_of::<Packet<'_>>() * 2)
                .ok_or("Ogg packet metadata exceeds allocation budget")?;
            stream
                .try_reserve(1)
                .map_err(|_| "Ogg packet allocation failed")?;
            stream.push(Packet {
                data,
                granule: None,
                eos: false,
            });
            packet_start = segment_start;
            continued = false;
        }
        if packet_start != segment_start {
            let tail = &bytes[packet_start..segment_start];
            pending
                .try_reserve(tail.len())
                .map_err(|_| "Ogg packet allocation failed")?;
            pending.extend_from_slice(tail);
        }
        if stream.len() != old_count
            && let Some(packet) = stream.last_mut()
        {
            packet.granule = granule;
            packet.eos = flags & 4 != 0 && !continued;
        }
        if flags & 4 != 0 {
            // An end page may hold no packet, or leave one unfinished.
            pending.clear();
            continued = false;
            serial = None;
        }
    }
    // At physical EOF the engine consumes completed packets and ignores an
    // unfinished tail. A damaged page leaves a gap in the sequence, which the
    // engine's reader reports as an error; the caller checks the headers.
    if streams.is_empty() {
        return Err("unterminated Ogg logical stream".into());
    }
    Ok(streams)
}

/// Finds the next whole page with a valid checksum, as the original's page
/// sync does. An incomplete page at the end of the file is ignored.
fn next_page<'a>(
    bytes: &'a [u8],
    cursor: &mut usize,
    summed: &mut usize,
) -> Result<Option<&'a [u8]>, String> {
    while let Some(skipped) = bytes[*cursor..].windows(4).position(|w| w == b"OggS") {
        let start = *cursor + skipped;
        let size = bytes.get(start..start + 27).and_then(|header| {
            let laces = bytes.get(start + 27..start + 27 + usize::from(header[26]))?;
            Some(27 + laces.len() + laces.iter().map(|&lace| usize::from(lace)).sum::<usize>())
        });
        let Some(page) = size.and_then(|size| bytes.get(start..start + size)) else {
            break;
        };
        *summed = summed
            .checked_sub(page.len())
            .ok_or("too many damaged Ogg pages")?;
        if checksum(page) == u32le(page, 22)? {
            *cursor = start + page.len();
            return Ok(Some(page));
        }
        *cursor = start + 1;
    }
    Ok(None)
}

pub(super) fn checksum(page: &[u8]) -> u32 {
    // Entry `[k][v]` is the remainder of byte `v` followed by `k` zero bytes.
    static TABLES: OnceLock<[[u32; 256]; 8]> = OnceLock::new();
    let tables = TABLES.get_or_init(|| {
        let mut tables = [[0u32; 256]; 8];
        for (value, entry) in (0u32..).zip(&mut tables[0]) {
            let mut crc = value << 24;
            for _ in 0..8 {
                crc = (crc << 1) ^ if crc >> 31 != 0 { 0x04c1_1db7 } else { 0 };
            }
            *entry = crc;
        }
        for index in 1..8 {
            for value in 0..256 {
                let crc = tables[index - 1][value];
                tables[index][value] = (crc << 8) ^ tables[0][(crc >> 24) as usize];
            }
        }
        tables
    });
    let step = |crc: u32, byte: u8| (crc << 8) ^ tables[0][((crc >> 24) as u8 ^ byte) as usize];
    let (head, body) = page.split_at(page.len().min(26));
    let mut crc = 0;
    for (index, &byte) in head.iter().enumerate() {
        crc = step(crc, if index < 22 { byte } else { 0 });
    }
    let (words, rest) = body.as_chunks::<8>();
    for word in words {
        let first = crc.to_be_bytes();
        crc = (0..8).fold(0, |sum, index| {
            let byte = word[index] ^ first.get(index).copied().unwrap_or(0);
            sum ^ tables[7 - index][usize::from(byte)]
        });
    }
    rest.iter().fold(crc, |crc, &byte| step(crc, byte))
}

pub(super) fn probe(bytes: &[u8]) -> Result<Vec<AudioInfo>, String> {
    let streams = packets(bytes)?;
    let mut infos = allocated(streams.len())?;
    for stream in streams {
        infos.push(vorbis::probe(&stream)?);
    }
    Ok(infos)
}

pub(super) fn decode(bytes: &[u8]) -> Result<Audio, String> {
    decode_with_limit(bytes, super::MAX_PCM_SAMPLES)
}

fn decode_with_limit(bytes: &[u8], limit: usize) -> Result<Audio, String> {
    let packets = packets(bytes)?;
    let mut streams = allocated(packets.len())?;
    let mut remaining = limit.min(super::MAX_PCM_SAMPLES);
    for stream in packets {
        let pcm = vorbis::decode(&stream, remaining)?;
        remaining -= pcm.samples.len();
        streams.push(pcm);
    }
    Ok(Audio { streams })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::tests::{page, silent_ogg};

    #[test]
    fn checksums_match_the_bitwise_definition_at_every_length() {
        let bytes: Vec<u8> = (0..400u32).map(|i| (i * i * 7 + i / 3) as u8).collect();
        for length in (27..80).chain([255, 400]) {
            let mut crc = 0u32;
            for (index, &byte) in bytes[..length].iter().enumerate() {
                if !(22..26).contains(&index) {
                    crc ^= u32::from(byte) << 24;
                }
                for _ in 0..8 {
                    let high = crc >> 31;
                    crc = (crc << 1) ^ (high * 0x04c1_1db7);
                }
            }
            assert_eq!(checksum(&bytes[..length]), crc, "{length}");
        }
    }

    #[test]
    fn packet_metadata_is_charged_before_allocation() {
        let bytes = silent_ogg(13, 2, 32003);
        assert!(packets_with_budget(&bytes, 0).is_err());
        let packet_bytes = std::mem::size_of::<Packet<'_>>();
        let exact = std::mem::size_of::<Vec<Packet<'_>>>()
            + std::mem::size_of::<usize>() * 3
            + packet_bytes * (4 + 6 * 2);
        assert!(packets_with_budget(&bytes, exact).is_ok());
        assert!(packets_with_budget(&bytes, exact - 1).is_err());
    }

    #[test]
    fn chained_pcm_uses_one_physical_file_sample_budget() {
        let mut bytes = silent_ogg(13, 2, 32003);
        bytes.extend_from_slice(&silent_ogg(29, 1, 22051));
        assert_eq!(decode_with_limit(&bytes, 273).unwrap().streams.len(), 2);
        assert!(decode_with_limit(&bytes, 272).is_err());
    }

    #[test]
    fn page_flags_sequence_and_continuations_are_validated_before_packets() {
        let body = [0x35; 255];
        let first = page(13, 0, 2, 0, &[1], &[7]);
        for invalid in [
            page(13, 2, 4, 1, &[1], &[9]),
            page(13, 1, 5, 1, &[1], &[9]),
            page(29, 1, 4, 1, &[1], &[9]),
        ] {
            let mut bytes = first.clone();
            bytes.extend_from_slice(&invalid);
            assert!(packets(&bytes).is_err());
        }
        // The unfinished packet is dropped, whatever the page says about it.
        for unfinished in [
            page(13, 1, 4, u64::MAX, &[255], &body),
            page(13, 1, 0, 0, &[255], &body),
        ] {
            let mut bytes = first.clone();
            bytes.extend_from_slice(&unfinished);
            assert_eq!(packets(&bytes).unwrap()[0].len(), 1);
        }
        let mut bytes = page(13, 0, 2, u64::MAX, &[255], &body);
        bytes.extend_from_slice(&page(13, 1, 4, 1, &[0], &[]));
        assert!(packets(&bytes).is_err()); // The continuation flag is missing.
        assert!(decode(&first).is_err()); // The Vorbis headers are incomplete.
        let mut duplicate = page(13, 0, 6, 0, &[1], &[7]);
        duplicate.extend_from_slice(&page(13, 0, 6, 0, &[1], &[9]));
        assert!(packets(&duplicate).is_err());
    }

    #[test]
    fn an_exact_255_byte_packet_uses_a_zero_length_continuation_segment() {
        let body = [0x35; 255];
        let mut bytes = page(13, 0, 2, u64::MAX, &[255], &body);
        bytes.extend_from_slice(&page(13, 1, 5, 91, &[0], &[]));
        let streams = packets(&bytes).unwrap();
        assert_eq!(&*streams[0][0].data, body);
        assert_eq!(streams[0][0].granule, Some(91));
        assert!(streams[0][0].eos);
    }
}
