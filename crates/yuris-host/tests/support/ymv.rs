fn segment(out: &mut Vec<u8>, marker: u8, bytes: &[u8]) {
    out.extend([255, marker]);
    out.extend((bytes.len() as u16 + 2).to_be_bytes());
    out.extend(bytes);
}

fn bits(out: &mut Vec<bool>, value: u32, count: u32) {
    out.extend((0..count).rev().map(|shift| value & (1 << shift) != 0));
}

// Unit quantizers and DC-only blocks give exactly the requested channel
// values after integer IDCT. RGB component names bypass YCbCr conversion.
pub fn jpeg(size: (u16, u16), values: &[u8]) -> Vec<u8> {
    let mut out = vec![255, 216];
    let mut quant = vec![0];
    quant.extend([1; 64]);
    segment(&mut out, 0xdb, &quant);
    let ids = if values.len() == 1 {
        &b"\x01"[..]
    } else {
        &b"RGB"[..]
    };
    let mut header = vec![8];
    header.extend(size.1.to_be_bytes());
    header.extend(size.0.to_be_bytes());
    header.push(ids.len() as u8);
    for &id in ids {
        header.extend([id, 0x11, 0]);
    }
    segment(&mut out, 0xc0, &header);
    let mut tables = vec![0, 0, 0, 0, 12];
    tables.extend([0; 12]);
    tables.extend(0..12);
    tables.extend([0x10, 1]);
    tables.extend([0; 15]);
    tables.push(0);
    segment(&mut out, 0xc4, &tables);
    let mut scan = vec![ids.len() as u8];
    for &id in ids {
        scan.extend([id, 0]);
    }
    scan.extend([0, 63, 0]);
    segment(&mut out, 0xda, &scan);
    let mut entropy = Vec::new();
    let mut predictor = vec![0i32; ids.len()];
    for _ in 0..usize::from(size.0).div_ceil(8) * usize::from(size.1).div_ceil(8) {
        for (previous, &value) in predictor.iter_mut().zip(values) {
            let dc = (i32::from(value) - 128) * 8;
            let delta = dc - *previous;
            *previous = dc;
            let count = 32 - delta.unsigned_abs().leading_zeros();
            bits(&mut entropy, count, 4);
            if count != 0 {
                let encoded = if delta < 0 {
                    delta + (1 << count) - 1
                } else {
                    delta
                };
                bits(&mut entropy, encoded as u32, count);
            }
            entropy.push(false);
        }
    }
    while !entropy.len().is_multiple_of(8) {
        entropy.push(true);
    }
    for octet in entropy.as_chunks::<8>().0 {
        let byte = octet
            .iter()
            .fold(0, |value, bit| value * 2 + u8::from(*bit));
        out.push(byte);
        if byte == 255 {
            out.push(0);
        }
    }
    out.extend([255, 217]);
    out
}

pub fn movie(mode: u32, frames: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let mut out = b"YSMV".to_vec();
    for field in [1, frames.len() as u32, mode, 9, 3, 31, 0] {
        out.extend(field.to_le_bytes());
    }
    let mut offset = 32 + frames.len() * 12;
    for (color, alpha) in frames {
        out.extend((offset as u32).to_le_bytes());
        offset += color.len() + alpha.len();
    }
    for (color, _) in frames {
        out.extend((color.len() as u32).to_le_bytes());
    }
    for (_, alpha) in frames {
        out.extend((alpha.len() as u32).to_le_bytes());
    }
    for (color, alpha) in frames {
        for plane in [color, alpha] {
            out.extend(
                plane
                    .iter()
                    .enumerate()
                    .map(|(i, v)| v ^ (0x10 + (i & 15) as u8)),
            );
        }
    }
    out
}
