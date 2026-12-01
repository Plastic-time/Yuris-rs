use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::sync::OnceLock;

use super::bits::{Bits, invalid};
use super::tables::ANALYSIS_WINDOW_Q21;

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
    position: u64,
    history: [[f64; 1024]; 2],
    channels: usize,
}

impl<R: Read> Mp2Audio<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader: BufReader::with_capacity(16 * 1024, reader),
            position: 0,
            history: [[0.0; 1024]; 2],
            channels: 0,
        }
    }

    fn byte(&mut self) -> io::Result<Option<u8>> {
        let mut byte = [0];
        if self.reader.read(&mut byte)? == 0 {
            return Ok(None);
        }
        self.position += 1;
        Ok(Some(byte[0]))
    }

    fn header(&mut self) -> io::Result<Option<(Header, u64)>> {
        let mut word = 0_u32;
        let mut count = 0_usize;
        while let Some(byte) = self.byte()? {
            word = (word << 8) | u32::from(byte);
            count += 1;
            if count >= 3 && word & 0xffffff == 0x494433 {
                let mut header = [0; 7];
                self.reader.read_exact(&mut header)?;
                self.position += 7;
                if !(2..=4).contains(&header[0]) || header[3..].iter().any(|&b| b & 128 != 0) {
                    return Err(invalid("invalid ID3 header"));
                }
                let size = header[3..]
                    .iter()
                    .fold(0_u64, |n, &b| (n << 7) | u64::from(b))
                    + if header[0] == 4 && header[2] & 16 != 0 {
                        10
                    } else {
                        0
                    };
                let copied = io::copy(&mut self.reader.by_ref().take(size), &mut io::sink())?;
                self.position += copied;
                if copied != size {
                    return Err(invalid("truncated ID3 tag"));
                }
                count = 0;
                word = 0;
            }
            if count >= 4
                && word & 0xffe0_0000 == 0xffe0_0000
                && (word >> 17) & 3 == 2
                && (word >> 19) & 3 != 1
                && (word >> 12) & 15 != 15
                && (word >> 10) & 3 != 3
            {
                return Header::parse(word).map(|header| Some((header, self.position - 4)));
            }
        }
        Ok(None)
    }

    pub fn next_block(&mut self) -> io::Result<Option<AudioBlock>> {
        let Some((header, offset)) = self.header()? else {
            return Ok(None);
        };
        let mut bytes = vec![0; header.bytes - 4];
        self.reader.read_exact(&mut bytes)?;
        self.position += bytes.len() as u64;
        let mut bits = Bits::new(&bytes);
        let expected_crc = if header.crc {
            Some(bits.read(16)? as u16)
        } else {
            None
        };
        let start = bits.position();
        let mut allocation = [[0_u32; 32]; 2];
        let mut scfsi = [[0_u8; 32]; 2];
        let mut scales = [[[0.0_f64; 3]; 32]; 2];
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
                let first = scale(&mut bits)?;
                scales[channel][band] = match scfsi[channel][band] {
                    0 => [first, scale(&mut bits)?, scale(&mut bits)?],
                    1 => [first, first, scale(&mut bits)?],
                    2 => [first; 3],
                    _ => {
                        let second = scale(&mut bits)?;
                        [first, second, second]
                    }
                };
            }
        }
        if self.channels != header.channels {
            self.history = [[0.0; 1024]; 2];
            self.channels = header.channels;
        }
        let mut samples = vec![0.0; 1152 * header.channels];
        for granule in 0..12 {
            let mut subbands = [[[0.0; 32]; 3]; 2];
            for band in 0..header.limit {
                for channel in 0..if band < header.bound {
                    header.channels
                } else {
                    1
                } {
                    let values = triplet(&mut bits, allocation[channel][band])?;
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
                for channel in 0..header.channels {
                    let output = synthesize(&mut self.history[channel], &subbands[channel][index]);
                    for (i, &sample) in output.iter().enumerate() {
                        samples[((granule * 3 + index) * 32 + i) * header.channels + channel] =
                            sample as f32;
                    }
                }
            }
        }
        Ok(Some(AudioBlock {
            sample_rate: header.rate,
            channels: header.channels as u16,
            samples,
            offset,
        }))
    }
}

impl<R: Read + Seek> Mp2Audio<R> {
    pub fn rewind(&mut self) -> io::Result<()> {
        self.reader.seek(SeekFrom::Start(0))?;
        self.position = 0;
        self.history = [[0.0; 1024]; 2];
        self.channels = 0;
        Ok(())
    }
}

fn crc_bit(crc: &mut u16, bit: u8) {
    let feedback = ((*crc >> 15) as u8) ^ bit;
    *crc <<= 1;
    if feedback & 1 != 0 {
        *crc ^= 0x8005;
    }
}

fn scale(bits: &mut Bits<'_>) -> io::Result<f64> {
    let index = bits.read(6)?;
    if index == 63 {
        return Err(invalid("reserved Layer II scale factor"));
    }
    Ok(2.0 * 2.0_f64.powf(-f64::from(index) / 3.0))
}

fn triplet(bits: &mut Bits<'_>, levels: u32) -> io::Result<[f64; 3]> {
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
        return Err(invalid("invalid grouped Layer II sample"));
    }
    for sample in &mut result {
        let code = if grouped {
            let code = group % levels;
            group /= levels;
            code
        } else {
            bits.read(width)?
        };
        if code >= levels {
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
