//! Eight-bit Huffman JPEG decoding for the host's image loader, and the
//! FILEACT export encoder.

mod encode;
mod pixels;
#[cfg(test)]
mod tests;

use std::io;

use crate::{Pixels, dimensions};
pub(crate) use encode::encode;
use pixels::{ColorSpace, Plane, expand_row, inverse_dct, raw_cmyk, rgba_row};

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
const COEFFICIENT_BYTES_LIMIT: usize = 160 * 1024 * 1024;
// A run of end-of-band codes makes a full pass over the image from a few bytes.
const SCAN_LIMIT: usize = 500;

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("JPEG {reason}"))
}

fn take<'a>(data: &mut &'a [u8], count: usize) -> io::Result<&'a [u8]> {
    let (part, rest) = data
        .split_at_checked(count)
        .ok_or_else(|| invalid("is truncated"))?;
    *data = rest;
    Ok(part)
}

fn word(bytes: &[u8]) -> usize {
    usize::from(u16::from_be_bytes([bytes[0], bytes[1]]))
}

pub(crate) fn header_size(bytes: &[u8]) -> io::Result<(u32, u32, u8)> {
    let mut data = bytes
        .strip_prefix(&[0xff, 0xd8])
        .ok_or_else(|| invalid("is missing SOI"))?;
    while let Some(kind) = marker(&mut data) {
        if matches!(kind, 0xd9 | 0xda) {
            break;
        }
        if matches!(kind, 0x01 | 0xd0..=0xd7) {
            continue;
        }
        let length = word(take(&mut data, 2)?)
            .checked_sub(2)
            .ok_or_else(|| invalid("has an invalid segment length"))?;
        let header = take(&mut data, length)?;
        if matches!(kind, 0xc0..=0xc2) {
            let [8, hi_y, lo_y, hi_x, lo_x, channels, ..] = header else {
                return Err(invalid("has an invalid eight-bit frame header"));
            };
            let (width, height) = dimensions(
                u16::from_be_bytes([*hi_x, *lo_x]).into(),
                u16::from_be_bytes([*hi_y, *lo_y]).into(),
            )?;
            if !matches!(channels, 1 | 3 | 4) {
                return Err(invalid("has an invalid component count"));
            }
            return Ok((width, height, *channels));
        }
    }
    Err(invalid("is missing a supported frame header"))
}

/// The next marker code. Like libjpeg, this skips bytes that belong to none.
fn marker(data: &mut &[u8]) -> Option<u8> {
    let mut after_ff = false;
    while let Some((&byte, rest)) = data.split_first() {
        *data = rest;
        match byte {
            0xff => after_ff = true,
            0 => after_ff = false,
            _ if after_ff => return Some(byte),
            _ => {}
        }
    }
    None
}

fn storage<T: Clone>(len: usize, fill: T) -> io::Result<Vec<T>> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(len)
        .map_err(|_| invalid("allocation failed"))?;
    values.resize(len, fill);
    Ok(values)
}

#[derive(Default)]
struct Tables {
    quantization: [Option<[u16; 64]>; 4],
    dc: [Option<Huffman>; 4],
    ac: [Option<Huffman>; 4],
}

impl Tables {
    fn quantization(&mut self, mut data: &[u8]) -> io::Result<()> {
        while !data.is_empty() {
            let spec = take(&mut data, 1)?[0];
            let index = usize::from(spec & 15);
            let precision = usize::from(spec >> 4) + 1;
            if index > 3 || precision > 2 {
                return Err(invalid("has an invalid quantization table"));
            }
            let mut quantization = [0; 64];
            for (&at, bytes) in ZIGZAG
                .iter()
                .zip(take(&mut data, 64 * precision)?.chunks_exact(precision))
            {
                let value = if precision == 1 {
                    u16::from(bytes[0])
                } else {
                    u16::from_be_bytes([bytes[0], bytes[1]])
                };
                if value == 0 {
                    return Err(invalid("has a zero quantizer"));
                }
                quantization[at] = value;
            }
            self.quantization[index] = Some(quantization);
        }
        Ok(())
    }

    fn huffman(&mut self, mut data: &[u8]) -> io::Result<()> {
        while !data.is_empty() {
            let header = take(&mut data, 17)?;
            let index = usize::from(header[0] & 15);
            let target = match header[0] >> 4 {
                0 if index < 4 => &mut self.dc[index],
                1 if index < 4 => &mut self.ac[index],
                _ => return Err(invalid("has an invalid Huffman table selector")),
            };
            let count: usize = header[1..].iter().map(|&n| usize::from(n)).sum();
            if !(1..=256).contains(&count) {
                return Err(invalid("has an invalid Huffman symbol count"));
            }
            *target = Some(Huffman::new(&header[1..], take(&mut data, count)?)?);
        }
        Ok(())
    }
}

struct Huffman {
    /// Code length and symbol for the codes of up to eight bits.
    short: [(u8, u8); 256],
    symbols: [u8; 256],
    limits: [u32; 16],
    offsets: [i32; 16],
}

impl Huffman {
    fn new(counts: &[u8], symbols: &[u8]) -> io::Result<Self> {
        let (mut code, mut offset) = (0, 0);
        let mut table = Self {
            short: [(0, 0); 256],
            symbols: [0; 256],
            limits: [0; 16],
            offsets: [0; 16],
        };
        table.symbols[..symbols.len()].copy_from_slice(symbols);
        for (i, &count) in counts.iter().enumerate() {
            let end = code + u32::from(count);
            // JPEG reserves the all-ones code for entropy padding.
            if end >= 2 << i {
                return Err(invalid("has overfull Huffman codes"));
            }
            if i < 8 {
                let spread = 1 << (7 - i);
                let first = code as usize * spread;
                for (n, entries) in table.short[first..end as usize * spread]
                    .chunks_exact_mut(spread)
                    .enumerate()
                {
                    entries.fill((i as u8 + 1, symbols[offset as usize + n]));
                }
            }
            table.offsets[i] = offset - code as i32;
            table.limits[i] = if count == 0 { 0 } else { end };
            offset += i32::from(count);
            code = end << 1;
        }
        Ok(table)
    }

    fn symbol(&self, bits: &mut Entropy<'_>) -> io::Result<u8> {
        bits.fill();
        if bits.available >= 8 {
            let (length, symbol) = self.short[(bits.buffer >> (bits.available - 8)) as u8 as usize];
            if length != 0 {
                bits.available -= length;
                return Ok(symbol);
            }
        }
        let mut code = 0;
        for (&end, &offset) in self.limits.iter().zip(&self.offsets) {
            code = 2 * code + bits.bits(1)?;
            if code < end {
                return self
                    .symbols
                    .get((code as i32 + offset) as usize)
                    .copied()
                    .ok_or_else(|| invalid("has an invalid Huffman code"));
            }
        }
        Err(invalid("has an invalid Huffman code"))
    }
}

struct Entropy<'a> {
    data: &'a [u8],
    buffer: u64,
    available: u8,
}

impl Entropy<'_> {
    /// Reads ahead up to the next marker, which stays in `data`.
    fn fill(&mut self) {
        while self.available <= 56 {
            let (byte, rest) = match self.data {
                [0xff, 0, rest @ ..] => (0xff, rest),
                [0xff, ..] | [] => return,
                [byte, rest @ ..] => (*byte, rest),
            };
            self.buffer = (self.buffer << 8) | u64::from(byte);
            self.available += 8;
            self.data = rest;
        }
    }

    fn bits(&mut self, count: u8) -> io::Result<u32> {
        if self.available < count {
            self.fill();
        }
        self.available = self
            .available
            .checked_sub(count)
            .ok_or_else(|| invalid("entropy ends before all scan blocks"))?;
        Ok((self.buffer >> self.available) as u32 & ((1 << count) - 1))
    }

    fn signed(&mut self, size: u8) -> io::Result<i32> {
        if size == 0 {
            return Ok(0);
        }
        if size > 16 {
            return Err(invalid("has an invalid coefficient magnitude"));
        }
        let raw = self.bits(size)? as i32;
        Ok(if raw < 1 << (size - 1) {
            raw + 1 - (1 << size)
        } else {
            raw
        })
    }
}

struct Component {
    id: u8,
    h: usize,
    v: usize,
    width: usize,
    height: usize,
    stride: usize,
    quantizer: usize,
    quantization: Option<[u16; 64]>,
    stages: [Option<u8>; 64],
    blocks: Vec<[i16; 64]>,
}

impl Component {
    fn decoded(&self, packed: bool) -> io::Result<Vec<u8>> {
        if self.stages[0].is_none() {
            return Err(invalid("is missing a DC scan"));
        }
        let quantization = self
            .quantization
            .ok_or_else(|| invalid("component has no quantization table"))?;
        let mut values = storage(self.width * self.height, 0u8)?;
        for by in (0..self.height).step_by(8) {
            for bx in (0..self.width).step_by(8) {
                let block = &self.blocks[(by / 8) * self.stride + bx / 8];
                let decoded = inverse_dct(block, &quantization, packed);
                let copy = (self.width - bx).min(8);
                for ny in 0..(self.height - by).min(8) {
                    let dest = (by + ny) * self.width + bx;
                    let src = ny * 8;
                    values[dest..dest + copy].copy_from_slice(&decoded[src..src + copy]);
                }
            }
        }
        Ok(values)
    }
}

struct Frame {
    progressive: bool,
    width: usize,
    height: usize,
    max_h: usize,
    max_v: usize,
    mcu_cols: usize,
    mcu_rows: usize,
    components: Vec<Component>,
}

impl Frame {
    fn header(data: &[u8], progressive: bool) -> io::Result<Self> {
        let Some((&8, size)) = data.split_first() else {
            return Err(invalid("requires eight-bit samples"));
        };
        let [y1, y2, x1, x2, count, rest @ ..] = size else {
            return Err(invalid("has a truncated frame header"));
        };
        let width = word(&[*x1, *x2]);
        let height = word(&[*y1, *y2]);
        dimensions(width as i64, height as i64)?;
        if !matches!(count, 1 | 3 | 4) || rest.len() != usize::from(*count) * 3 {
            return Err(invalid("has an invalid component list"));
        }
        let mut components = Vec::with_capacity(usize::from(*count));
        for info in rest.as_chunks::<3>().0 {
            let (h, v) = (usize::from(info[1] >> 4), usize::from(info[1] & 15));
            if !(1..=4).contains(&h)
                || !(1..=4).contains(&v)
                || info[2] > 3
                || components.iter().any(|c: &Component| c.id == info[0])
            {
                return Err(invalid("has invalid sampling factors or component IDs"));
            }
            components.push(Component {
                id: info[0],
                h,
                v,
                width: 0,
                height: 0,
                stride: 0,
                quantizer: usize::from(info[2]),
                quantization: None,
                stages: [None; 64],
                blocks: Vec::new(),
            });
        }
        let max_h = components.iter().map(|c| c.h).max().unwrap_or(1);
        let max_v = components.iter().map(|c| c.v).max().unwrap_or(1);
        if components
            .iter()
            .any(|c| max_h % c.h != 0 || max_v % c.v != 0)
        {
            return Err(invalid("has unsupported MCU sampling"));
        }
        let mcu_cols = width.div_ceil(8 * max_h);
        let mcu_rows = height.div_ceil(8 * max_v);
        let mut bytes = 0;
        for component in &mut components {
            component.width = (width * component.h).div_ceil(max_h);
            component.height = (height * component.v).div_ceil(max_v);
            component.stride = mcu_cols * component.h;
            let blocks = component.stride * mcu_rows * component.v;
            bytes += blocks * size_of::<[i16; 64]>();
            if bytes > COEFFICIENT_BYTES_LIMIT {
                return Err(invalid("coefficient buffer exceeds 160 MiB"));
            }
        }
        for component in &mut components {
            component.blocks = storage(component.stride * mcu_rows * component.v, [0; 64])?;
        }
        Ok(Self {
            progressive,
            width,
            height,
            max_h,
            max_v,
            mcu_cols,
            mcu_rows,
            components,
        })
    }

    fn scan<'a>(
        &mut self,
        header: &[u8],
        data: &'a [u8],
        tables: &Tables,
        interval: usize,
    ) -> io::Result<&'a [u8]> {
        let Some((&count, info)) = header.split_first() else {
            return Err(invalid("has an empty scan header"));
        };
        let count = usize::from(count);
        if count == 0 || count > self.components.len() || info.len() != 2 * count + 3 {
            return Err(invalid("has an invalid scan component count"));
        }
        let (selectors, spectral) = info.split_at(2 * count);
        let (start, end) = (usize::from(spectral[0]), usize::from(spectral[1]));
        let (high, low) = (spectral[2] >> 4, spectral[2] & 15);
        if !self.progressive && (start, end, high, low) != (0, 63, 0, 0)
            || self.progressive
                && (start > end
                    || end > 63
                    || start == 0 && end != 0
                    || start > 0 && count != 1
                    || low > 13
                    || high != 0 && high != low + 1)
        {
            return Err(invalid("has invalid spectral selection"));
        }
        let mut scan = Vec::with_capacity(count);
        for id in selectors.as_chunks::<2>().0 {
            let index = self
                .components
                .iter()
                .position(|c| c.id == id[0])
                .ok_or_else(|| invalid("scan references an unknown component"))?;
            let component = &mut self.components[index];
            let stages = &mut component.stages[start..=end];
            let previous = (high != 0).then_some(high);
            if stages.iter().any(|stage| *stage != previous) {
                return Err(invalid("scan repeats or refines missing coefficients"));
            }
            stages.fill(Some(low));
            if component.quantization.is_none() {
                component.quantization = Some(
                    tables.quantization[component.quantizer]
                        .ok_or_else(|| invalid("scan has no quantization table"))?,
                );
            }
            let (dc_index, ac_index) = (usize::from(id[1] >> 4), usize::from(id[1] & 15));
            if dc_index > 3 || ac_index > 3 {
                return Err(invalid("scan selects an invalid Huffman table"));
            }
            let dc = tables.dc[dc_index].as_ref();
            let ac = tables.ac[ac_index].as_ref();
            if start == 0 && high == 0 && dc.is_none() || end > 0 && ac.is_none() {
                return Err(invalid("scan has no Huffman table"));
            }
            scan.push((index, dc, ac));
        }
        let interleaved = count != 1;
        let blocks: usize = scan
            .iter()
            .map(|&(index, ..)| self.components[index].h * self.components[index].v)
            .sum();
        if interleaved && blocks > 10 {
            return Err(invalid("has more than ten blocks in an MCU"));
        }
        let cols = if interleaved {
            self.mcu_cols
        } else {
            self.components[scan[0].0].width.div_ceil(8)
        };
        let rows = if interleaved {
            self.mcu_rows
        } else {
            self.components[scan[0].0].height.div_ceil(8)
        };
        let mut bits = Entropy {
            data,
            buffer: 0,
            available: 0,
        };
        let mut predictors = [0; 4];
        let mut eob = 0;
        let mut restart = 0xd0;
        for y in 0..rows {
            for x in 0..cols {
                let mcu = y * cols + x;
                if interval != 0 && mcu != 0 && mcu.is_multiple_of(interval) {
                    if eob != 0 || marker(&mut bits.data) != Some(restart) {
                        return Err(invalid("has an invalid restart marker"));
                    }
                    restart = 0xd0 + ((restart + 1) & 7);
                    bits.available = 0;
                    predictors.fill(0);
                }
                for &(index, dc, ac) in &scan {
                    let component = &mut self.components[index];
                    let (h, v) = if interleaved {
                        (component.h, component.v)
                    } else {
                        (1, 1)
                    };
                    for by in y * v..(y + 1) * v {
                        for bx in x * h..(x + 1) * h {
                            let block = &mut component.blocks[by * component.stride + bx];
                            if start == 0 {
                                if high == 0 {
                                    let size = dc.unwrap().symbol(&mut bits)?;
                                    let value = predictors[index] + bits.signed(size)?;
                                    block[0] = coefficient(value << low)?;
                                    predictors[index] = value;
                                } else {
                                    block[0] |= (bits.bits(1)? as i16) << low;
                                }
                            }
                            if end > 0 {
                                let order = &ZIGZAG[start.max(1)..=end];
                                let table = ac.unwrap();
                                if high == 0 {
                                    ac_initial(
                                        block,
                                        order,
                                        table,
                                        &mut bits,
                                        low,
                                        self.progressive,
                                        &mut eob,
                                    )?;
                                } else {
                                    ac_refine(block, order, table, &mut bits, low, &mut eob)?;
                                }
                            }
                        }
                    }
                }
            }
        }
        if eob != 0 {
            return Err(invalid("has a progressive run past the end of a scan"));
        }
        Ok(bits.data)
    }

    fn render(self, jfif: bool, adobe: Option<u8>, version: Option<u32>) -> io::Result<Pixels> {
        let color = match self.components.len() {
            1 => ColorSpace::Gray,
            3 if jfif || adobe.is_some_and(|value| value != 0) => ColorSpace::YCbCr,
            3 if adobe == Some(0) || self.components.iter().map(|c| c.id).eq(*b"RGB") => {
                ColorSpace::Rgb
            }
            3 => ColorSpace::YCbCr,
            4 if adobe.is_some_and(|value| value != 0) => ColorSpace::Ycck,
            4 => ColorSpace::Cmyk,
            _ => return Err(invalid("has an unsupported color space")),
        };
        let mut samples = Vec::with_capacity(self.components.len());
        for component in self.components {
            let (width, height) = (component.width, component.height);
            let values = component.decoded(version.is_some_and(|v| v > 247))?;
            samples.push((values, width, height, component.h, component.v));
        }
        let planes: Vec<_> = samples
            .iter()
            .map(|(values, width, height, h, v)| Plane {
                samples: values,
                width: *width,
                height: *height,
                stride: *width,
                h: *h,
                v: *v,
            })
            .collect();
        let mut channels = storage(self.width, [0; 4])?;
        let mut output = storage(self.width * self.height * 4, 0u8)?;
        for (y, row) in output.chunks_exact_mut(self.width * 4).enumerate() {
            for (index, plane) in planes.iter().enumerate() {
                expand_row(
                    plane,
                    [self.max_h, self.max_v],
                    y,
                    |x, value| {
                        channels[x][index] = value;
                    },
                    self.width,
                );
            }
            let pixels = row.as_chunks_mut::<4>().0;
            if version.is_some() && planes.len() == 4 {
                // The game takes one byte per pixel from a non-RGB scanline.
                // A CMYK row therefore supplies its first width bytes.
                for (x, group) in pixels.chunks_mut(4).enumerate() {
                    for (pixel, luma) in group.iter_mut().zip(raw_cmyk(channels[x], color)) {
                        *pixel = [luma, luma, luma, 255];
                    }
                }
            } else {
                rgba_row(pixels, &channels, color);
            }
        }
        Pixels::from_raw(self.width as u32, self.height as u32, output)
            .ok_or_else(|| invalid("could not form the output image"))
    }
}

fn coefficient(value: i32) -> io::Result<i16> {
    i16::try_from(value).map_err(|_| invalid("coefficient exceeds the signed 16-bit range"))
}

fn ac_initial(
    block: &mut [i16; 64],
    order: &[usize],
    table: &Huffman,
    bits: &mut Entropy<'_>,
    low: u8,
    progressive: bool,
    eob: &mut usize,
) -> io::Result<()> {
    if *eob != 0 {
        *eob -= 1;
        return Ok(());
    }
    let mut at = 0;
    while at < order.len() {
        let code = table.symbol(bits)?;
        let (run, size) = (code >> 4, code & 15);
        if size == 0 {
            if run == 15 {
                at += 16;
                if at > order.len() {
                    return Err(invalid("zero run exceeds spectral selection"));
                }
            } else {
                if progressive {
                    *eob = (1 << run) + bits.bits(run)? as usize - 1;
                } else if run != 0 {
                    return Err(invalid("has a progressive code in a sequential scan"));
                }
                break;
            }
        } else {
            at += usize::from(run);
            let &index = order
                .get(at)
                .ok_or_else(|| invalid("run exceeds spectral selection"))?;
            block[index] = coefficient(bits.signed(size)? << low)?;
            at += 1;
        }
    }
    Ok(())
}

fn refine(value: &mut i16, bits: &mut Entropy<'_>, step: i16) -> io::Result<()> {
    if bits.bits(1)? == 1 && *value & step == 0 {
        let change = if *value < 0 { -step } else { step };
        *value = coefficient(i32::from(*value) + i32::from(change))?;
    }
    Ok(())
}

fn ac_refine(
    block: &mut [i16; 64],
    order: &[usize],
    table: &Huffman,
    bits: &mut Entropy<'_>,
    low: u8,
    eob: &mut usize,
) -> io::Result<()> {
    let step = 1 << low;
    let mut at = 0;
    if *eob == 0 {
        while at < order.len() {
            let code = table.symbol(bits)?;
            let (run, size) = (code >> 4, code & 15);
            let new = match size {
                0 if run == 15 => 0,
                0 => {
                    *eob = (1 << run) + bits.bits(run)? as usize;
                    break;
                }
                1 => {
                    if bits.bits(1)? == 0 {
                        -step
                    } else {
                        step
                    }
                }
                _ => return Err(invalid("has invalid AC refinement")),
            };
            let mut remaining = run;
            loop {
                let &index = order
                    .get(at)
                    .ok_or_else(|| invalid("refinement run exceeds spectral selection"))?;
                at += 1;
                let value = &mut block[index];
                if *value != 0 {
                    refine(value, bits, step)?;
                } else if remaining == 0 {
                    *value = new;
                    break;
                } else {
                    remaining -= 1;
                }
            }
        }
    }
    if *eob != 0 {
        for &index in &order[at..] {
            if block[index] != 0 {
                refine(&mut block[index], bits, step)?;
            }
        }
        *eob -= 1;
    }
    Ok(())
}

pub(crate) fn decode(bytes: &[u8], version: Option<u32>) -> io::Result<Pixels> {
    let (frame, jfif, adobe) = read_frame(bytes)?;
    frame.render(jfif, adobe, version)
}

pub(crate) fn decode_gray(bytes: &[u8], version: Option<u32>) -> io::Result<image::GrayImage> {
    if header_size(bytes)?.2 != 1 {
        return Err(invalid("alpha plane is not grayscale"));
    }
    let (frame, _, _) = read_frame(bytes)?;
    let values = frame.components[0].decoded(version.is_some_and(|v| v > 247))?;
    image::GrayImage::from_raw(frame.width as u32, frame.height as u32, values)
        .ok_or_else(|| invalid("could not form grayscale output"))
}

fn read_frame(bytes: &[u8]) -> io::Result<(Frame, bool, Option<u8>)> {
    let mut data = bytes
        .strip_prefix(&[0xff, 0xd8])
        .ok_or_else(|| invalid("is missing SOI"))?;
    let mut tables = Tables::default();
    let mut frame = None;
    let mut interval = 0;
    let mut jfif = false;
    let mut adobe = None;
    let mut scans = 0;
    loop {
        // A file may end without EOI once its scans are complete.
        let kind = marker(&mut data).unwrap_or(0xd9);
        match kind {
            0xd9 => break,
            0x01 | 0xd0..=0xd7 => continue,
            0xd8 => return Err(invalid("has an unexpected standalone marker")),
            _ => {}
        }
        let length = word(take(&mut data, 2)?);
        let segment = take(
            &mut data,
            length
                .checked_sub(2)
                .ok_or_else(|| invalid("has an invalid segment length"))?,
        )?;
        match kind {
            0xc0..=0xc2 => {
                if frame.is_some() {
                    return Err(invalid("has multiple frame headers"));
                }
                frame = Some(Frame::header(segment, kind == 0xc2)?);
            }
            0xc4 => tables.huffman(segment)?,
            0xda => {
                let active = frame
                    .as_mut()
                    .ok_or_else(|| invalid("scan precedes the frame"))?;
                scans += 1;
                if scans > SCAN_LIMIT {
                    return Err(invalid("has more than 500 scans"));
                }
                data = active.scan(segment, data, &tables, interval)?;
            }
            0xdb => tables.quantization(segment)?,
            0xdd if segment.len() == 2 => interval = word(segment),
            0xe0 if segment.starts_with(b"JFIF\0") => jfif = true,
            0xee if segment.len() >= 12 && segment.starts_with(b"Adobe") => {
                adobe = Some(segment[11])
            }
            0xe0..=0xef | 0xfe => {}
            _ => return Err(invalid("uses an unsupported marker")),
        }
    }
    Ok((
        frame.ok_or_else(|| invalid("is missing a frame"))?,
        jfif,
        adobe,
    ))
}
