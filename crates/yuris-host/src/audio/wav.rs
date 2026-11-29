use super::{AudioInfo, MAX_PCM_SAMPLES, Pcm, allocated, quantize, u16le, u32le};

struct Wave<'a> {
    format: u16,
    channels: u16,
    rate: u32,
    bits: u16,
    data: &'a [u8],
}

fn parse(bytes: &[u8]) -> Result<Wave<'_>, String> {
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err("invalid RIFF WAVE header".into());
    }
    let end = usize::try_from(u32le(bytes, 4)?)
        .map_err(|_| "WAV size overflow")?
        .checked_add(8)
        .ok_or("WAV size overflow")?;
    if end < 12 || end > bytes.len() {
        return Err("truncated RIFF WAVE file".into());
    }
    let mut position = 12usize;
    let mut format = None;
    let mut data = None;
    while position < end {
        let header = bytes
            .get(position..position.saturating_add(8))
            .ok_or("truncated WAV chunk")?;
        let size = usize::try_from(u32le(header, 4)?).map_err(|_| "WAV chunk overflow")?;
        let start = position + 8;
        let next = start.checked_add(size).ok_or("WAV chunk overflow")?;
        if next > end {
            return Err("WAV chunk exceeds RIFF data".into());
        }
        match &header[..4] {
            b"fmt " if format.is_none() => format = Some(&bytes[start..next]),
            b"data" if data.is_none() => data = Some(&bytes[start..next]),
            _ => {}
        }
        position = next.checked_add(size & 1).ok_or("WAV padding overflow")?;
        if position > end {
            return Err("missing WAV chunk padding".into());
        }
    }
    let fmt = format.ok_or("WAV has no format chunk")?;
    if fmt.len() < 16 {
        return Err("truncated WAV format".into());
    }
    let mut encoding = u16le(fmt, 0)?;
    let channels = u16le(fmt, 2)?;
    let rate = u32le(fmt, 4)?;
    let block = u16le(fmt, 12)?;
    let bits = u16le(fmt, 14)?;
    if encoding == 0xfffe {
        if fmt.len() < 40 || u16le(fmt, 16)? < 22 {
            return Err("truncated extensible WAV format".into());
        }
        let valid = u16le(fmt, 18)?;
        if valid == 0
            || valid > bits
            || fmt[26..40] != [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]
        {
            return Err("invalid extensible WAV subformat".into());
        }
        encoding = u16le(fmt, 24)?;
    }
    if channels == 0 || rate == 0 {
        return Err("zero WAV channel count or sample rate".into());
    }
    if !matches!((encoding, bits), (1, 8 | 16 | 24 | 32) | (3, 32 | 64)) {
        return Err(format!(
            "unsupported WAV encoding {encoding} with {bits} bits"
        ));
    }
    let expected = u32::from(channels) * u32::from(bits / 8);
    if u32::from(block) != expected
        || u32le(fmt, 8)? != rate.checked_mul(expected).ok_or("WAV byte rate overflow")?
    {
        return Err("inconsistent WAV block alignment or byte rate".into());
    }
    let data = data.ok_or("WAV has no data chunk")?;
    if data.len() % usize::from(block) != 0 {
        return Err("WAV data ends inside a sample frame".into());
    }
    Ok(Wave {
        format: encoding,
        channels,
        rate,
        bits,
        data,
    })
}

pub(super) fn probe(bytes: &[u8]) -> Result<AudioInfo, String> {
    let wave = parse(bytes)?;
    Ok(AudioInfo {
        sample_rate: wave.rate,
        channels: wave.channels,
        bits_per_sample: wave.bits,
        frames: wave.data.len() as u64 / u64::from(wave.bits / 8) / u64::from(wave.channels),
        comments: Vec::new(),
    })
}

pub(super) fn decode(bytes: &[u8]) -> Result<Pcm, String> {
    let wave = parse(bytes)?;
    let width = usize::from(wave.bits / 8);
    let count = wave.data.len() / width;
    if count > MAX_PCM_SAMPLES {
        return Err("decoded WAV exceeds the PCM sample limit".into());
    }
    let mut samples = allocated(count)?;
    for sample in wave.data.chunks_exact(width) {
        let value = match (wave.format, wave.bits) {
            (1, 8) => (i16::from(sample[0]) - 128) << 8,
            (1, 16) => i16::from_le_bytes([sample[0], sample[1]]),
            (1, 24) => i16::from_le_bytes([sample[1], sample[2]]),
            (1, 32) => i16::from_le_bytes([sample[2], sample[3]]),
            (3, 32) => {
                let value = f32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]);
                if !value.is_finite() {
                    return Err("non-finite WAV sample".into());
                }
                quantize(f64::from(value))
            }
            (3, 64) => {
                let value = f64::from_le_bytes(sample.try_into().map_err(|_| "WAV float width")?);
                if !value.is_finite() {
                    return Err("non-finite WAV sample".into());
                }
                quantize(value)
            }
            _ => return Err("unsupported WAV sample".into()),
        };
        samples.push(value);
    }
    Ok(Pcm {
        sample_rate: wave.rate,
        channels: wave.channels,
        bits_per_sample: wave.bits,
        samples,
        comments: Vec::new(),
    })
}
