//! Vorbis I packet decoding, following the Xiph.Org format specification.

mod bits;
mod book;
mod floor;
mod mdct;
mod residue;

use bits::{Bits, Error, ilog};
use book::Book;
use floor::Floor;
use mdct::Mdct;
use residue::Residue;

use super::{AudioInfo, MAX_PCM_SAMPLES, Pcm, allocated, ogg::Packet, quantize, u32le};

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
}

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
            let mut budget = bytes.len().saturating_mul(128).min(64 * 1024 * 1024);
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
            Ok(Self {
                books,
                floors,
                residues,
                mappings,
                modes,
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

struct Timeline {
    skip: u64,
    frames: u64,
}

fn timeline(headers: &Headers, packets: &[Packet<'_>]) -> Result<Timeline, String> {
    let mut previous: Option<usize> = None;
    let mut raw_frames = 0u64;
    let mut first_span = 0u64;
    let mut offset = None;
    let mut final_granule = None;
    for packet in &packets[3..] {
        let mut bits = Bits::new(&packet.data);
        if let Some(frame) = headers
            .setup
            .frame_header(&mut bits, &headers.identification)
            .map_err(|error| error.to_string())?
        {
            if let Some(old) = previous {
                let span = (old / 4 + frame.n / 4) as u64;
                if first_span == 0 {
                    first_span = span;
                }
                // Decoding time follows the packets, not the trimmed length.
                raw_frames += span;
                if raw_frames * headers.identification.channels as u64 > MAX_PCM_SAMPLES as u64 {
                    return Err("decoded Vorbis exceeds the PCM sample limit".into());
                }
            }
            previous = Some(frame.n);
            if let Some(granule) = packet.granule {
                if packet.eos {
                    final_granule = Some(granule);
                } else if raw_frames > 0 {
                    let new_offset = i128::from(granule) - i128::from(raw_frames);
                    if let Some(old_offset) = offset {
                        if old_offset != new_offset {
                            return Err("inconsistent Vorbis page granule position".into());
                        }
                    } else {
                        offset = Some(new_offset);
                    }
                }
            }
        }
    }
    // A complete physical EOF may omit EOS. Its last completed packet still
    // needs a granule; the span checks below never invent missing PCM.
    let granule = final_granule
        .or_else(|| packets.last().and_then(|packet| packet.granule))
        .ok_or("Vorbis stream has no final granule position")?;
    let offset = offset.unwrap_or(0);
    let skip = u64::try_from((-offset).max(0)).map_err(|_| "Vorbis starting offset overflow")?;
    if skip > first_span {
        return Err("Vorbis initial trimming exceeds the first overlap span".into());
    }
    let raw_end = i128::from(granule) - offset;
    if raw_end < i128::from(skip) || raw_end > i128::from(raw_frames) {
        return Err("Vorbis final granule exceeds decoded packet span".into());
    }
    Ok(Timeline {
        skip,
        frames: raw_end as u64 - skip,
    })
}

pub(super) fn probe(packets: &[Packet<'_>]) -> Result<AudioInfo, String> {
    let headers = headers(packets)?;
    let timeline = timeline(&headers, packets)?;
    Ok(AudioInfo {
        sample_rate: headers.identification.rate,
        channels: headers.identification.channels as u16,
        bits_per_sample: 16,
        frames: timeline.frames,
        comments: headers.comments,
    })
}

pub(super) fn decode(packets: &[Packet<'_>], sample_limit: usize) -> Result<Pcm, String> {
    let headers = headers(packets)?;
    let timeline = timeline(&headers, packets)?;
    let id = &headers.identification;
    let count = usize::try_from(timeline.frames)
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
    let mut raw_frame = 0u64;
    for packet in &packets[3..] {
        let mut bits = Bits::new(&packet.data);
        let Some(frame) = headers
            .setup
            .frame_header(&mut bits, id)
            .map_err(|error| error.to_string())?
        else {
            continue;
        };
        let block = headers
            .setup
            .frame(&mut bits, id, &frame, &transforms)
            .map_err(|error| error.to_string())?;
        if let Some(old) = previous {
            let output = mdct::overlap(&old, &block);
            for values in output.chunks_exact(id.channels) {
                if raw_frame >= timeline.skip && raw_frame - timeline.skip < timeline.frames {
                    samples.extend(
                        values
                            .iter()
                            .map(|&value| quantize(f64::from(value as f32))),
                    );
                }
                raw_frame += 1;
            }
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

    fn timeline_packets(first_granule: u64, final_granule: u64) -> Vec<Packet<'static>> {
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
    fn granules_support_negative_start_trimming_positive_origins_and_tail_trimming() {
        let headers = timeline_headers();
        let negative = timeline(&headers, &timeline_packets(43, 91)).unwrap();
        assert_eq!((negative.skip, negative.frames), (5, 91));
        let positive = timeline(&headers, &timeline_packets(53, 101)).unwrap();
        assert_eq!((positive.skip, positive.frames), (0, 96));
        let truncated = timeline(&headers, &timeline_packets(48, 89)).unwrap();
        assert_eq!((truncated.skip, truncated.frames), (0, 89));
        assert!(timeline(&headers, &timeline_packets(48, 97)).is_err());
        // Trimming to one frame does not make the packets cheaper to decode.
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
        let mut inconsistent = timeline_packets(48, 91);
        inconsistent[5].eos = false;
        assert!(timeline(&headers, &inconsistent).is_err());
        let mut overtrim = timeline_packets(48, 91);
        overtrim[4].granule = None;
        overtrim[5].eos = false;
        overtrim[5].granule = Some(0);
        overtrim.push(Packet {
            data: Cow::Borrowed(&[0]),
            granule: Some(1),
            eos: true,
        });
        assert!(timeline(&headers, &overtrim).is_err());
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
