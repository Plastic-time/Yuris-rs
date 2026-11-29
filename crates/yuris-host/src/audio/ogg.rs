use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::OnceLock;

use super::{Audio, AudioInfo, allocated, u32le, vorbis};

pub(super) struct Packet<'a> {
    pub data: Cow<'a, [u8]>,
    pub granule: Option<u64>,
    pub eos: bool,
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
        if header[4] != 0 || header[5] & !7 != 0 {
            return Err("invalid Ogg page header".into());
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
            u64::from_le_bytes(header[6..14].try_into().map_err(|_| "Ogg granule width")?);
        let granule = (raw_granule != u64::MAX).then_some(raw_granule);
        if granule.is_some_and(|value| value > i64::MAX as u64) {
            return Err("negative Ogg granule position".into());
        }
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
        if stream.len() != old_count {
            if let Some(packet) = stream.last_mut() {
                packet.granule = granule;
                packet.eos = flags & 4 != 0 && !continued;
            }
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
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|index| {
            let mut value = (index as u32) << 24;
            for _ in 0..8 {
                value = (value << 1)
                    ^ if value & 0x8000_0000 != 0 {
                        0x04c1_1db7
                    } else {
                        0
                    };
            }
            value
        })
    });
    let mut crc = 0u32;
    for (index, &byte) in page.iter().enumerate() {
        let value = if (22..26).contains(&index) { 0 } else { byte };
        crc = (crc << 8) ^ table[((crc >> 24) as u8 ^ value) as usize];
    }
    crc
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
