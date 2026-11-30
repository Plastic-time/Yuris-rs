//! Vorbis I packet decoding, following the Xiph.Org format specification.

mod bits;
mod book;
mod floor;
mod mdct;
mod residue;
#[path = "stream_vorbis.rs"]
mod stream;

pub(super) use stream::Stream;

use std::ops::Range;

use bits::{Bits, Error, ilog};
use book::Book;
use floor::Floor;
use mdct::Mdct;
use residue::Residue;

use super::{AudioInfo, MAX_PCM_SAMPLES, Pcm, allocated, ogg::Packet, quantize, u32le};

/// Bounds the descriptors of empty comments, which outweigh the file's bytes.
const MAX_COMMENT_BYTES: usize = 64 * 1024 * 1024;

struct Identification {
    rate: u32,
    channels: usize,
    blocks: [usize; 2],
}

struct Mapping {
    coupling: Vec<(usize, usize)>,
    mux: Vec<usize>,
    submaps: Vec<(usize, usize)>,
}

struct Mode {
    long: bool,
    mapping: usize,
}

struct Setup {
    books: Vec<Book>,
    floors: Vec<Floor>,
    residues: Vec<Residue>,
    mappings: Vec<Mapping>,
    modes: Vec<Mode>,
    allocation_bound: usize,
}

#[derive(Clone)]
struct FrameHeader {
    mode: usize,
    n: usize,
    previous_long: bool,
    next_long: bool,
}

struct Headers {
    identification: Identification,
    comments: Vec<Vec<u8>>,
    setup: Setup,
}

fn header(packet: &[u8], kind: u8) -> Result<&[u8], String> {
    if packet.get(..7) != Some(&[kind, b'v', b'o', b'r', b'b', b'i', b's']) {
        return Err(format!("invalid Vorbis header type {kind}"));
    }
    Ok(&packet[7..])
}

fn identification(packet: &[u8]) -> Result<Identification, String> {
    let bytes = header(packet, 1)?;
    if bytes.len() < 23 || u32le(bytes, 0)? != 0 {
        return Err("invalid Vorbis identification version or size".into());
    }
    let channels = usize::from(bytes[4]);
    let rate = u32le(bytes, 5)?;
    let small = bytes[21] & 15;
    let large = bytes[21] >> 4;
    if channels == 0
        || rate == 0
        || !(6..=13).contains(&small)
        || !(small..=13).contains(&large)
        || bytes[22] & 1 == 0
    {
        return Err("invalid Vorbis channels, sample rate, block sizes or framing".into());
    }
    Ok(Identification {
        rate,
        channels,
        blocks: [1 << small, 1 << large],
    })
}

fn comments(packet: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    let bytes = header(packet, 3)?;
    let vendor = usize::try_from(u32le(bytes, 0)?).map_err(|_| "Vorbis vendor size overflow")?;
    let mut cursor = 4usize
        .checked_add(vendor)
        .ok_or("Vorbis vendor size overflow")?;
    let count = u32le(bytes, cursor)? as usize;
    cursor += 4;
    if count > bytes.len().saturating_sub(cursor) / 4 {
        return Err("Vorbis comment count exceeds packet".into());
    }
    if count > MAX_COMMENT_BYTES / std::mem::size_of::<Vec<u8>>() {
        return Err("too many Vorbis comments".into());
    }
    let mut comments = allocated(count)?;
    for _ in 0..count {
        let size = u32le(bytes, cursor)? as usize;
        cursor += 4;
        let end = cursor
            .checked_add(size)
            .ok_or("Vorbis comment size overflow")?;
        comments.push(
            bytes
                .get(cursor..end)
                .ok_or("truncated Vorbis comment")?
                .to_vec(),
        );
        cursor = end;
    }
    if bytes.get(cursor).is_none_or(|value| value & 1 == 0) {
        return Err("missing Vorbis comment framing bit".into());
    }
    Ok(comments)
}

impl Setup {
    fn read(packet: &[u8], channels: usize) -> Result<Self, String> {
        let bytes = header(packet, 5)?;
        let mut bits = Bits::new(bytes);
        let result = (|| -> bits::Result<Self> {
            // A compact setup may declare millions of entries. Charge the actual
            // representation before allocation instead of trusting those counts.
            let initial_budget = bytes.len().saturating_mul(128).min(64 * 1024 * 1024);
            let mut budget = initial_budget;
            let count = bits.read(8)? as usize + 1;
            let mut books = Vec::with_capacity(count);
            for _ in 0..count {
                books.push(Book::read(&mut bits, &mut budget)?);
            }
            let time_count = bits.read(6)? + 1;
            for _ in 0..time_count {
                if bits.read(16)? != 0 {
                    return Err(Error::Invalid("reserved Vorbis time transform"));
                }
            }
            let floor_count = bits.read(6)? as usize + 1;
            let mut floors = Vec::with_capacity(floor_count);
            for _ in 0..floor_count {
                floors.push(Floor::read(&mut bits, &books)?);
            }
            let residue_count = bits.read(6)? as usize + 1;
            let mut residues = Vec::with_capacity(residue_count);
            for _ in 0..residue_count {
                residues.push(Residue::read(&mut bits, &books)?);
            }
            let mapping_count = bits.read(6)? as usize + 1;
            let mut mappings = Vec::with_capacity(mapping_count);
            for _ in 0..mapping_count {
                if bits.read(16)? != 0 {
                    return Err(Error::Invalid("reserved Vorbis mapping type"));
                }
                let submap_count = if bits.flag()? {
                    bits.read(4)? as usize + 1
                } else {
                    1
                };
                let coupling_count = if bits.flag()? {
                    bits.read(8)? as usize + 1
                } else {
                    0
                };
                let mut coupling = Vec::with_capacity(coupling_count);
                for _ in 0..coupling_count {
                    let magnitude = bits.read(ilog(channels - 1))? as usize;
                    let angle = bits.read(ilog(channels - 1))? as usize;
                    if magnitude >= channels || angle >= channels || magnitude == angle {
                        return Err(Error::Invalid("invalid Vorbis coupling channels"));
                    }
                    coupling.push((magnitude, angle));
                }
                if bits.read(2)? != 0 {
                    return Err(Error::Invalid("reserved Vorbis mapping flags"));
                }
                let mut mux = Vec::with_capacity(channels);
                for _ in 0..channels {
                    let index = if submap_count > 1 {
                        bits.read(4)? as usize
                    } else {
                        0
                    };
                    if index >= submap_count {
                        return Err(Error::Invalid("invalid Vorbis submap index"));
                    }
                    mux.push(index);
                }
                let mut submaps = Vec::with_capacity(submap_count);
                for _ in 0..submap_count {
                    bits.read(8)?;
                    let floor = bits.read(8)? as usize;
                    let residue = bits.read(8)? as usize;
                    if floor >= floors.len() || residue >= residues.len() {
                        return Err(Error::Invalid("invalid Vorbis floor or residue index"));
                    }
                    submaps.push((floor, residue));
                }
                mappings.push(Mapping {
                    coupling,
                    mux,
                    submaps,
                });
            }
            let mode_count = bits.read(6)? as usize + 1;
            let mut modes = Vec::with_capacity(mode_count);
            for _ in 0..mode_count {
                let long = bits.flag()?;
                if bits.read(16)? != 0 || bits.read(16)? != 0 {
                    return Err(Error::Invalid("reserved Vorbis window or transform"));
                }
                let mapping = bits.read(8)? as usize;
                if mapping >= mappings.len() {
                    return Err(Error::Invalid("invalid Vorbis mode mapping"));
                }
                modes.push(Mode { long, mapping });
            }
            if !bits.flag()? {
                return Err(Error::Invalid("missing Vorbis setup framing bit"));
            }
            // Codebook allocation is charged above. Other setup arrays are
            // bounded by their encoded fields and cost at most 128 bytes per
            // setup byte. Book structs also contain an inline lookup table.
            let allocation_bound = initial_budget - budget
                + books.capacity() * std::mem::size_of::<Book>()
                + bytes.len().saturating_mul(128);
            Ok(Self {
                books,
                floors,
                residues,
                mappings,
                modes,
                allocation_bound,
            })
        })();
        result.map_err(|error| error.to_string())
    }

    fn frame_header(
        &self,
        bits: &mut Bits<'_>,
        id: &Identification,
    ) -> bits::Result<Option<FrameHeader>> {
        if bits.flag()? {
            return Ok(None);
        }
        let mode = bits.read(ilog(self.modes.len() - 1))? as usize;
        let selected = self
            .modes
            .get(mode)
            .ok_or(Error::Invalid("invalid Vorbis packet mode"))?;
        let previous_long = !selected.long || bits.flag()?;
        let next_long = !selected.long || bits.flag()?;
        Ok(Some(FrameHeader {
            mode,
            n: id.blocks[usize::from(selected.long)],
            previous_long,
            next_long,
        }))
    }

    fn frame(
        &self,
        bits: &mut Bits<'_>,
        id: &Identification,
        header: &FrameHeader,
        transforms: &[Mdct; 2],
    ) -> bits::Result<Vec<Vec<f64>>> {
        let mode = &self.modes[header.mode];
        let mapping = &self.mappings[mode.mapping];
        let mut floors = Vec::with_capacity(id.channels);
        for channel in 0..id.channels {
            let floor = mapping.submaps[mapping.mux[channel]].0;
            match self.floors[floor].decode(bits, &self.books, header.n / 2) {
                Ok(value) => floors.push(value),
                Err(Error::End) => return Ok(vec![vec![0.0; header.n]; id.channels]),
                Err(error) => return Err(error),
            }
        }
        let mut skip = floors.iter().map(Option::is_none).collect::<Vec<_>>();
        for &(magnitude, angle) in &mapping.coupling {
            if !skip[magnitude] || !skip[angle] {
                skip[magnitude] = false;
                skip[angle] = false;
            }
        }
        let mut spectrum = vec![vec![0.0; header.n / 2]; id.channels];
        for (submap, &(_, residue)) in mapping.submaps.iter().enumerate() {
            let channels = (0..id.channels)
                .filter(|&channel| mapping.mux[channel] == submap)
                .collect::<Vec<_>>();
            self.residues[residue].decode(bits, &self.books, &channels, &skip, &mut spectrum)?;
        }
        uncouple(&mut spectrum, &mapping.coupling);
        let mut pcm = Vec::with_capacity(id.channels);
        for (mut channel, floor) in spectrum.into_iter().zip(floors) {
            if let Some(floor) = floor {
                for (value, amplitude) in channel.iter_mut().zip(floor) {
                    *value *= amplitude;
                }
                if channel.iter().any(|value| !value.is_finite()) {
                    return Err(Error::Invalid("non-finite Vorbis spectrum"));
                }
                let block = transforms[usize::from(mode.long)].inverse(
                    &channel,
                    header.previous_long,
                    header.next_long,
                );
                if block.iter().any(|value| !value.is_finite()) {
                    return Err(Error::Invalid("non-finite Vorbis transform"));
                }
                pcm.push(block);
            } else {
                pcm.push(vec![0.0; header.n]);
            }
        }
        Ok(pcm)
    }
}

fn uncouple(spectrum: &mut [Vec<f64>], coupling: &[(usize, usize)]) {
    for &(magnitude, angle) in coupling.iter().rev() {
        let (magnitude, angle) = if magnitude < angle {
            let (low, high) = spectrum.split_at_mut(angle);
            (&mut low[magnitude], &mut high[0])
        } else {
            let (low, high) = spectrum.split_at_mut(magnitude);
            (&mut high[0], &mut low[angle])
        };
        for (m, a) in magnitude.iter_mut().zip(angle) {
            let (new_m, new_a) = if *m > 0.0 {
                if *a > 0.0 {
                    (*m, *m - *a)
                } else {
                    (*m + *a, *m)
                }
            } else if *a > 0.0 {
                (*m, *m + *a)
            } else {
                (*m - *a, *m)
            };
            *m = new_m;
            *a = new_a;
        }
    }
}

impl Headers {
    /// The next audio packet's header. A packet that ends before its mode is
    /// complete, such as an empty one, is dropped like a non-audio packet.
    fn audio_header(&self, bits: &mut Bits<'_>) -> Result<Option<FrameHeader>, String> {
        match self.setup.frame_header(bits, &self.identification) {
            Err(Error::End) => Ok(None),
            result => result.map_err(|error| error.to_string()),
        }
    }
}

fn headers(packets: &[Packet<'_>]) -> Result<Headers, String> {
    if packets.len() < 3 {
        return Err("Vorbis stream has fewer than three headers".into());
    }
    let identification = identification(&packets[0].data)?;
    let comments = comments(&packets[1].data)?;
    let setup = Setup::read(&packets[2].data, identification.channels)?;
    Ok(Headers {
        identification,
        comments,
        setup,
    })
}

/// Which frames of each decoded block are played. Observed in 555 `0x488c87`
/// (block input): the first granule trims the start, an end-of-stream granule
/// trims the end, and other granules only move the position.
#[derive(Clone, Default)]
struct Trim {
    previous: Option<usize>,
    raw_frames: u64,
    /// Frames since the start or since the last packet without audio, which
    /// the original sees as a gap in the packet numbers.
    counted: Option<u64>,
    position: Option<i128>,
}

impl Trim {
    fn skip(&mut self) {
        self.counted = None;
        self.position = None;
    }

    /// Returns the played range of the span that this block completes.
    fn block(&mut self, n: usize, granule: Option<i64>, eos: bool) -> Range<usize> {
        let span = self.previous.map_or(0, |old| old / 4 + n / 4);
        self.previous = Some(n);
        self.raw_frames += span as u64;
        let counted = self.counted.map_or(0, |counted| counted + span as u64);
        self.counted = Some(counted);
        let expected = match self.position {
            Some(position) => position + span as i128,
            None => i128::from(counted),
        };
        let first = self.position.is_none();
        let Some(granule) = granule.map(i128::from) else {
            if !first {
                self.position = Some(expected);
            }
            return 0..span;
        };
        self.position = Some(granule);
        // Only the frames that this block adds are still unread.
        let extra = (expected - granule).clamp(0, span as i128) as usize;
        if eos {
            0..span - extra
        } else if first {
            extra..span
        } else {
            0..span
        }
    }
}

/// Frames to play. Bounds the whole packet sequence before any is decoded.
fn timeline(headers: &Headers, packets: &[Packet<'_>]) -> Result<u64, String> {
    let mut trim = Trim::default();
    let mut frames = 0;
    for packet in &packets[3..] {
        if let Some(frame) = headers.audio_header(&mut Bits::new(&packet.data))? {
            frames += trim.block(frame.n, packet.granule, packet.eos).len() as u64;
            // Decoding time follows the packets, not the trimmed length.
            if trim.raw_frames * headers.identification.channels as u64 > MAX_PCM_SAMPLES as u64 {
                return Err("decoded Vorbis exceeds the PCM sample limit".into());
            }
        } else {
            trim.skip();
        }
    }
    if trim.raw_frames == 0 {
        return Err("Vorbis stream has no audio".into());
    }
    Ok(frames)
}

pub(super) fn probe(packets: &[Packet<'_>]) -> Result<AudioInfo, String> {
    let headers = headers(packets)?;
    let frames = timeline(&headers, packets)?;
    Ok(AudioInfo {
        sample_rate: headers.identification.rate,
        channels: headers.identification.channels as u16,
        bits_per_sample: 16,
        frames,
        comments: headers.comments,
    })
}

pub(super) fn decode(packets: &[Packet<'_>], sample_limit: usize) -> Result<Pcm, String> {
    let headers = headers(packets)?;
    let frames = timeline(&headers, packets)?;
    let id = &headers.identification;
    let count = usize::try_from(frames)
        .ok()
        .and_then(|frames| frames.checked_mul(id.channels))
        .ok_or("Vorbis sample count overflow")?;
    if count > MAX_PCM_SAMPLES.min(sample_limit) {
        return Err("decoded Vorbis exceeds the PCM sample limit".into());
    }
    let mut samples = allocated(count)?;
    let transforms = [
        Mdct::new(id.blocks[0], id.blocks[0]),
        Mdct::new(id.blocks[1], id.blocks[0]),
    ];
    let mut previous: Option<Vec<Vec<f64>>> = None;
    let mut trim = Trim::default();
    for (index, packet) in packets.iter().enumerate().skip(3) {
        let mut bits = Bits::new(&packet.data);
        let Some(mut frame) = headers.audio_header(&mut bits)? else {
            trim.skip();
            continue;
        };
        if frame.n == id.blocks[1] {
            // The original shapes a long block by its neighbors' sizes, which
            // valid streams repeat in the packet's window flags.
            let next = packets[index + 1..]
                .iter()
                .find_map(|packet| {
                    headers
                        .audio_header(&mut Bits::new(&packet.data))
                        .transpose()
                })
                .transpose()?;
            frame.previous_long = trim.previous.is_none_or(|n| n == id.blocks[1]);
            frame.next_long = next.is_none_or(|next| next.n == id.blocks[1]);
        }
        let block = headers
            .setup
            .frame(&mut bits, id, &frame, &transforms)
            .map_err(|error| error.to_string())?;
        let played = trim.block(frame.n, packet.granule, packet.eos);
        if let Some(old) = previous {
            let output = mdct::overlap(&old, &block);
            let played = played.start * id.channels..played.end * id.channels;
            samples.extend(output[played].iter().map(|&value| pcm(value)));
        }
        previous = Some(block);
        if samples.len() == count {
            break;
        }
    }
    if samples.len() != count {
        return Err("Vorbis output length does not match granule position".into());
    }
    Ok(Pcm {
        sample_rate: id.rate,
        channels: id.channels as u16,
        bits_per_sample: 16,
        samples,
        comments: headers.comments,
    })
}

/// The original's decoder keeps its output as `f32` before it rounds.
fn pcm(value: f64) -> i16 {
    quantize(f64::from(value as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[test]
    fn identification_limits_are_checked_without_depending_on_audio_packet_lengths() {
        let mut id = [0u8; 30];
        id[..7].copy_from_slice(b"\x01vorbis");
        id[11] = 2;
        id[12..16].copy_from_slice(&32003u32.to_le_bytes());
        id[28] = 0x76;
        id[29] = 1;
        assert!(identification(&id).is_ok());
        for (offset, value) in [(7, 1), (11, 0), (28, 0x75), (28, 0xe6), (28, 0x67), (29, 0)] {
            let mut invalid = id;
            invalid[offset] = value;
            assert!(
                identification(&invalid).is_err(),
                "offset {offset} value {value}"
            );
        }
        id[12..16].fill(0);
        assert!(identification(&id).is_err());
    }

    #[test]
    fn comment_lengths_count_and_framing_are_bounded_by_the_packet() {
        let mut packet = b"\x03vorbis".to_vec();
        packet.extend_from_slice(&0u32.to_le_bytes());
        packet.extend_from_slice(&1u32.to_le_bytes());
        packet.extend_from_slice(&3u32.to_le_bytes());
        packet.extend_from_slice(b"A=B");
        packet.push(1);
        assert_eq!(comments(&packet).unwrap(), [b"A=B".to_vec()]);
        for size in 0..packet.len() {
            assert!(comments(&packet[..size]).is_err());
        }
        for offset in [7, 11, 15] {
            let mut invalid = packet.clone();
            invalid[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(comments(&invalid).is_err());
        }
        *packet.last_mut().unwrap() = 0;
        assert!(comments(&packet).is_err());
    }

    fn timeline_headers() -> Headers {
        Headers {
            identification: Identification {
                rate: 32003,
                channels: 2,
                blocks: [64, 128],
            },
            comments: Vec::new(),
            setup: Setup {
                allocation_bound: 0,
                books: Vec::new(),
                floors: Vec::new(),
                residues: Vec::new(),
                mappings: Vec::new(),
                modes: vec![
                    Mode {
                        long: false,
                        mapping: 0,
                    },
                    Mode {
                        long: true,
                        mapping: 0,
                    },
                ],
            },
        }
    }

    fn timeline_packets(first_granule: i64, final_granule: i64) -> Vec<Packet<'static>> {
        let mut packets = (0..3)
            .map(|_| Packet {
                data: Cow::Borrowed(&[]),
                granule: Some(0),
                eos: false,
            })
            .collect::<Vec<_>>();
        packets.extend([
            Packet {
                data: Cow::Borrowed(&[0]),
                granule: None,
                eos: false,
            },
            Packet {
                data: Cow::Borrowed(&[2]),
                granule: Some(first_granule),
                eos: false,
            },
            Packet {
                data: Cow::Borrowed(&[0]),
                granule: Some(final_granule),
                eos: true,
            },
        ]);
        packets
    }

    #[test]
    fn mode_width_does_not_consume_window_flags_or_single_mode_payload() {
        let headers = timeline_headers();
        let mut bits = Bits::new(&[0b0000_0110]);
        let frame = headers
            .setup
            .frame_header(&mut bits, &headers.identification)
            .unwrap()
            .unwrap();
        assert_eq!(
            (frame.mode, frame.n, frame.previous_long, frame.next_long),
            (1, 128, true, false)
        );
        assert_eq!(bits.remaining(), 4);

        let mut single = timeline_headers();
        single.setup.modes.truncate(1);
        let mut bits = Bits::new(&[0b0000_0010]);
        let frame = single
            .setup
            .frame_header(&mut bits, &single.identification)
            .unwrap()
            .unwrap();
        assert_eq!((frame.mode, frame.n), (0, 64));
        assert_eq!(bits.remaining(), 7);
    }

    #[test]
    fn the_first_and_final_granules_trim_only_the_block_that_carries_them() {
        let headers = timeline_headers();
        let frames = |packets: &[Packet<'_>]| timeline(&headers, packets).unwrap();
        // Blocks 64, 128, 64 give spans of 48 and 48 frames.
        let ranges = |granules: [Option<i64>; 3], eos: bool| {
            let mut trim = Trim::default();
            trim.block(64, granules[0], false);
            [
                trim.block(128, granules[1], false),
                trim.block(64, granules[2], eos),
            ]
        };
        assert_eq!(ranges([None, Some(43), Some(91)], true), [5..48, 0..48]);
        assert_eq!(ranges([None, Some(53), Some(101)], true), [0..48, 0..48]);
        assert_eq!(ranges([None, Some(48), Some(89)], true), [0..48, 0..41]);
        // Neither trim reaches past its own block.
        assert_eq!(ranges([None, Some(0), Some(48)], true), [48..48, 0..48]);
        assert_eq!(ranges([None, Some(48), Some(1)], true), [0..48, 0..0]);
        assert_eq!(ranges([None, None, Some(89)], true), [0..48, 0..41]);
        assert_eq!(ranges([None, None, Some(89)], false), [0..48, 7..48]);
        // A position past the packets adds nothing. Without an end-of-stream
        // flag a short one removes nothing.
        assert_eq!(ranges([None, Some(48), Some(97)], true), [0..48, 0..48]);
        assert_eq!(ranges([None, Some(48), Some(89)], false), [0..48, 0..48]);
        assert_eq!(ranges([None, None, None], false), [0..48, 0..48]);
        assert_eq!(frames(&timeline_packets(43, 91)), 91);
        // Blocks without a granule still move a known position.
        let mut quiet = timeline_packets(48, 96);
        quiet[5].granule = None;
        quiet[5].eos = false;
        quiet.push(Packet {
            data: Cow::Borrowed(&[0]),
            granule: Some(48 + 48 + 30),
            eos: true,
        });
        assert_eq!(frames(&quiet), 48 + 48 + 30);
        // A stream may trim to nothing.
        let mut nothing = timeline_packets(0, 0);
        nothing[5].eos = true;
        assert_eq!(frames(&nothing), 0);
        // A jump moves the position the final trim is measured from.
        let mut jump = timeline_packets(48, 91);
        jump[5].eos = false;
        jump.push(Packet {
            data: Cow::Borrowed(&[0]),
            granule: Some(91 + 30),
            eos: true,
        });
        assert_eq!(frames(&jump), 48 + 48 + 30);
    }

    #[test]
    fn output_is_narrowed_to_f32_before_it_is_rounded() {
        // Above the half as an f64, exactly the half as an f32.
        let value = 0.5 / 32768.0 * (1.0 + 1e-9);
        assert_eq!(quantize(value), 1);
        assert_eq!(pcm(value), 0);
    }

    #[test]
    fn comment_descriptors_are_bounded_before_allocation() {
        let count = MAX_COMMENT_BYTES / std::mem::size_of::<Vec<u8>>() + 1;
        let mut packet = b"\x03vorbis\0\0\0\0".to_vec();
        packet.extend_from_slice(&(count as u32).to_le_bytes());
        packet.resize(packet.len() + count * 4, 0);
        packet.push(1);
        assert!(comments(&packet).is_err());
        packet[11..15].copy_from_slice(&(count as u32 - 1).to_le_bytes());
        let end = packet.len() - 1 - 4;
        packet.truncate(end);
        packet.push(1);
        assert_eq!(comments(&packet).unwrap().len(), count - 1);
    }

    fn packet_without_audio() -> Packet<'static> {
        Packet {
            data: Cow::Borrowed(&[1]),
            granule: None,
            eos: false,
        }
    }

    #[test]
    fn packets_without_audio_leave_the_overlap_alone() {
        let headers = timeline_headers();
        let mut packets = timeline_packets(48, 96);
        // An empty packet, and one that ends inside its mode number and flags.
        for data in [&[][..], &[1]] {
            packets.insert(
                4,
                Packet {
                    data: Cow::Borrowed(data),
                    granule: Some(7),
                    eos: false,
                },
            );
        }
        assert_eq!(timeline(&headers, &packets).unwrap(), 96);
        packets.truncate(4);
        assert!(timeline(&headers, &packets).is_err());
        // The position is forgotten, and counting restarts at the next block:
        // an end granule measured from the start no longer trims.
        let mut packets = timeline_packets(48, 91);
        packets.insert(
            5,
            Packet {
                data: Cow::Borrowed(&[1]),
                granule: None,
                eos: false,
            },
        );
        assert_eq!(timeline(&headers, &packets).unwrap(), 96);
        // Forgetting the position makes the next granule a first one, which
        // is compared with the frames since the gap.
        let mut packets = timeline_packets(48, 5);
        packets.insert(5, packet_without_audio());
        packets.push(Packet {
            data: Cow::Borrowed(&[0]),
            granule: Some(25),
            eos: true,
        });
        packets[6].eos = false;
        assert_eq!(timeline(&headers, &packets).unwrap(), 48 + 48 + 20);
        let mut packets = timeline_packets(48, 5);
        packets.truncate(5);
        packets.push(packet_without_audio());
        for (granule, eos) in [(None, false), (Some(20), true)] {
            packets.push(Packet {
                data: Cow::Borrowed(&[0]),
                granule,
                eos,
            });
        }
        assert_eq!(timeline(&headers, &packets).unwrap(), 48 + 48 + 20);
        packets.truncate(3);
        assert!(timeline(&headers, &packets).is_err());
    }

    #[test]
    fn trimming_does_not_lift_the_packet_length_limit() {
        let headers = timeline_headers();
        let mut trimmed = timeline_packets(48, 1);
        let long = (0..MAX_PCM_SAMPLES / 2 / 64).map(|_| Packet {
            data: Cow::Borrowed(&[2][..]),
            granule: None,
            eos: false,
        });
        trimmed.splice(5.., long);
        trimmed.push(Packet {
            data: Cow::Borrowed(&[0]),
            granule: Some(1),
            eos: true,
        });
        assert!(timeline(&headers, &trimmed).is_err());
    }

    #[test]
    fn packet_header_eop_is_distinct_from_nominal_floor_and_residue_eop() {
        let mut headers = timeline_headers();
        assert!(matches!(
            headers
                .setup
                .frame_header(&mut Bits::new(&[]), &headers.identification),
            Err(Error::End)
        ));
        assert!(
            headers
                .setup
                .frame_header(&mut Bits::new(&[1]), &headers.identification)
                .unwrap()
                .is_none()
        );
        headers.setup.modes.push(Mode {
            long: false,
            mapping: 0,
        });
        assert!(
            headers
                .setup
                .frame_header(&mut Bits::new(&[0b110]), &headers.identification)
                .is_err()
        );
        let mut encoded = crate::audio::tests::BitWriter::default();
        encoded.put(1, 16);
        encoded.put(0, 5);
        encoded.put(0, 2);
        encoded.put(6, 4);
        headers
            .setup
            .floors
            .push(Floor::read(&mut Bits::new(&encoded.bytes), &[]).unwrap());
        headers.setup.mappings.push(Mapping {
            coupling: Vec::new(),
            mux: vec![0, 0],
            submaps: vec![(0, 0)],
        });
        let transforms = [Mdct::new(64, 64), Mdct::new(128, 64)];
        let frame = FrameHeader {
            mode: 0,
            n: 64,
            previous_long: true,
            next_long: true,
        };
        let block = headers
            .setup
            .frame(
                &mut Bits::new(&[1]),
                &headers.identification,
                &frame,
                &transforms,
            )
            .unwrap();
        assert_eq!(block, vec![vec![0.0; 64]; 2]);
    }

    #[test]
    fn coupling_covers_all_signed_quadrants_and_zero_boundaries() {
        let mut spectrum = vec![
            vec![7., 7., -7., -7., 0., 7.],
            vec![3., -3., 3., -3., -3., 0.],
        ];
        uncouple(&mut spectrum, &[(0, 1)]);
        assert_eq!(spectrum[0], [7., 4., -7., -4., 3., 7.]);
        assert_eq!(spectrum[1], [4., 7., -4., -7., 0., 7.]);
    }
}
