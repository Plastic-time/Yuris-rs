use std::io;

use super::{Fault, Host, Operands, Program, Record, State, format, pack, take, take_word, unpack};
use crate::vm::LayerOperation;

/// Untransformed row-major RGBA8 cells. Alpha bytes do not imply an alpha flag.
pub struct SavedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl SavedImage {
    /// Allocate a bounded image before the host copies its backing cells.
    pub fn new(width: u32, height: u32) -> io::Result<Self> {
        let length = pixel_length(width, height)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "saved image dimensions"))?;
        let mut rgba = Vec::new();
        rgba.try_reserve_exact(length).map_err(io::Error::other)?;
        rgba.resize(length, 0);
        Ok(Self {
            width,
            height,
            rgba,
        })
    }
}

fn pixel_length(width: u32, height: u32) -> Result<usize, Fault> {
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|&n| (1..=8192).contains(&width) && height != 0 && n <= super::MAX_DATA)
        .ok_or(Fault::Invalid("saved image dimensions"))
}

/// The native bitmap object at the start of a record and its pixel rows.
struct Layout {
    header: usize,
    /// Offset of the width in the object; the height follows it.
    dimensions: usize,
    rows: Rows,
    /// Older LOAD handlers refuse a pixel length that 3 does not divide,
    /// also when each pixel has four bytes.
    multiple_of_three: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rows {
    /// BGR cells, padded to four bytes, from the bottom row upward. The
    /// separate alpha plane is not saved.
    PaddedBgrBottomUp,
    BgraBottomUp,
    BgraTopDown,
}

impl Rows {
    fn stride(self, width: usize) -> usize {
        match self {
            Self::PaddedBgrBottomUp => (width * 3).next_multiple_of(4),
            Self::BgraBottomUp | Self::BgraTopDown => width * 4,
        }
    }
}

impl Layout {
    fn for_version(version: u32) -> Result<Self, Fault> {
        let (header, dimensions, rows, multiple_of_three) = match version {
            247 => (0xb0, 0x48, Rows::PaddedBgrBottomUp, true),
            290 => (0x298, 0x258, Rows::BgraBottomUp, true),
            481 => (0x640, 0x78, Rows::BgraTopDown, false),
            500 => (0x7e0, 0x258, Rows::BgraTopDown, false),
            555 => (0x690, 0x88, Rows::BgraTopDown, false),
            _ => return Err(Fault::Unsupported("image saves in this script version")),
        };
        Ok(Self {
            header,
            dimensions,
            rows,
            multiple_of_three,
        })
    }

    /// The byte length of the stored rows. Dimensions are checked first.
    fn stored_length(&self, width: u32, height: u32) -> Result<usize, Fault> {
        pixel_length(width, height)?;
        Ok(self.rows.stride(width as usize) * height as usize)
    }

    /// Where the stored pixels hold the given row, counted from the top.
    fn row_start(&self, row: usize, width: u32, height: u32) -> usize {
        let row = match self.rows {
            Rows::BgraTopDown => row,
            Rows::PaddedBgrBottomUp | Rows::BgraBottomUp => height as usize - 1 - row,
        };
        row * self.rows.stride(width as usize)
    }
}

pub(super) fn target<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<Option<Vec<u8>>, Fault> {
    let version = input.script.header.version;
    // The older handlers also build a name from NO alone.
    if input.argument(b"ID").is_none()
        && (!matches!(version, 247 | 290) || input.argument(b"NO").is_none())
    {
        return Ok(None);
    }
    Layout::for_version(version)?;
    let name = crate::vm::layer::saved_image_name(program, state, input)?;
    match host.layer(&name, 0, LayerOperation::Query(b"EXIST")) {
        Ok(Some(1)) => Ok(Some(name)),
        Ok(Some(_)) => Err(Fault::Invalid("missing image save/load layer")),
        Ok(None) => Err(Fault::Unsupported("image layer queries")),
        Err(error) => Err(Fault::Host(error)),
    }
}

pub(super) fn encode(version: u32, image: &SavedImage) -> Result<Record, Fault> {
    let layout = Layout::for_version(version)?;
    let (header, dimensions) = (layout.header, layout.dimensions);
    if image.rgba.len() != pixel_length(image.width, image.height)? {
        return Err(Fault::Invalid("saved image pixel length"));
    }
    let length = layout.stored_length(image.width, image.height)?;
    let mut raw = Vec::new();
    raw.try_reserve_exact(8 + header + length)
        .map_err(Fault::Allocation)?;
    raw.resize(8 + header + length, 0);
    raw[..4].copy_from_slice(&(header as u32).to_le_bytes());
    raw[4..8].copy_from_slice(&(length as u32).to_le_bytes());
    raw[8 + dimensions..12 + dimensions].copy_from_slice(&image.width.to_le_bytes());
    raw[12 + dimensions..16 + dimensions].copy_from_slice(&image.height.to_le_bytes());
    if version == 247 {
        // The 247 reader also copies the pixel depth. It is always 24.
        raw[8 + 0x74] = 24;
    }
    let pixels = &mut raw[8 + header..];
    for (row, source) in image
        .rgba
        .chunks_exact(image.width as usize * 4)
        .enumerate()
    {
        let row = &mut pixels[layout.row_start(row, image.width, image.height)..];
        let source = source.as_chunks::<4>().0;
        if layout.rows == Rows::PaddedBgrBottomUp {
            for (bgr, rgba) in row.as_chunks_mut::<3>().0.iter_mut().zip(source) {
                *bgr = [rgba[2], rgba[1], rgba[0]];
            }
        } else {
            for (bgra, rgba) in row.as_chunks_mut::<4>().0.iter_mut().zip(source) {
                *bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
            }
        }
    }
    // The native readers use nothing else from the opaque object header.
    Ok(Record {
        kind: 1,
        aux: 1,
        variable: 0,
        raw_length: raw.len() as u32,
        payload: if version == 247 {
            raw
        } else {
            pack(&raw, format::Codec::Zlib)?
        },
    })
}

pub(super) fn decode(version: u32, record: Record) -> Result<SavedImage, Fault> {
    let layout = Layout::for_version(version)?;
    let (header, dimensions) = (layout.header, layout.dimensions);
    let raw = if version == 247 {
        record.payload
    } else {
        unpack(
            &record.payload,
            record.raw_length as usize,
            format::Codec::Zlib,
        )?
    };
    let mut bytes = raw.as_slice();
    if take_word(&mut bytes)? as usize != header {
        return Err(Fault::Invalid("saved image header length"));
    }
    let length = take_word(&mut bytes)? as usize;
    let object = take(&mut bytes, header)?;
    let word =
        |at| u32::from_le_bytes([object[at], object[at + 1], object[at + 2], object[at + 3]]);
    let (width, height) = (word(dimensions), word(dimensions + 4));
    if length != layout.stored_length(width, height)?
        || bytes.len() != length
        || layout.multiple_of_three && !length.is_multiple_of(3)
    {
        return Err(Fault::Invalid("saved image pixel length"));
    }
    let mut image = SavedImage::new(width, height).map_err(Fault::Host)?;
    for (row, target) in image.rgba.chunks_exact_mut(width as usize * 4).enumerate() {
        let row = &bytes[layout.row_start(row, width, height)..];
        let target = target.as_chunks_mut::<4>().0;
        if layout.rows == Rows::PaddedBgrBottomUp {
            for (rgba, bgr) in target.iter_mut().zip(row.as_chunks::<3>().0) {
                *rgba = [bgr[2], bgr[1], bgr[0], 255];
            }
        } else {
            for (rgba, bgra) in target.iter_mut().zip(row.as_chunks::<4>().0) {
                *rgba = [bgra[2], bgra[1], bgra[0], bgra[3]];
            }
        }
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Version, header length and the offset of the dimensions.
    const LAYOUTS: [(u32, usize, usize); 5] = [
        (247, 0xb0, 0x48),
        (290, 0x298, 0x258),
        (481, 0x640, 0x78),
        (500, 0x7e0, 0x258),
        (555, 0x690, 0x88),
    ];

    fn record(version: u32, raw: &[u8]) -> Record {
        Record {
            kind: 1,
            aux: 1,
            variable: 0,
            raw_length: raw.len() as u32,
            payload: if version == 247 {
                raw.to_vec()
            } else {
                pack(raw, format::Codec::Zlib).unwrap()
            },
        }
    }

    fn body(version: u32, record: &Record) -> Vec<u8> {
        assert_eq!((record.kind, record.aux, record.variable), (1, 1, 0));
        if version == 247 {
            assert_eq!(record.raw_length as usize, record.payload.len());
            return record.payload.clone();
        }
        unpack(
            &record.payload,
            record.raw_length as usize,
            format::Codec::Zlib,
        )
        .unwrap()
    }

    /// The bytes an engine stores for a bitmap two cells wide and three high.
    fn native_raw(version: u32, header: usize, dimensions: usize) -> Vec<u8> {
        let rows: [&[u8]; 3] = if version == 247 {
            [
                &[0x33, 0x22, 0x11, 0x66, 0x55, 0x44, 0, 0],
                &[3, 2, 1, 6, 5, 4, 0, 0],
                &[0xb3, 0xb2, 0xb1, 0xb6, 0xb5, 0xb4, 0, 0],
            ]
        } else {
            [
                &[0x33, 0x22, 0x11, 0, 0x66, 0x55, 0x44, 207],
                &[3, 2, 1, 7, 6, 5, 4, 8],
                &[0xb3, 0xb2, 0xb1, 0xb7, 0xb6, 0xb5, 0xb4, 0xb8],
            ]
        };
        let mut raw = vec![0xa5; 8 + header];
        raw[..4].copy_from_slice(&(header as u32).to_le_bytes());
        raw[4..8].copy_from_slice(&24u32.to_le_bytes());
        raw[8 + dimensions..12 + dimensions].copy_from_slice(&2u32.to_le_bytes());
        raw[12 + dimensions..16 + dimensions].copy_from_slice(&3u32.to_le_bytes());
        if matches!(version, 247 | 290) {
            raw.extend(rows.into_iter().rev().flatten());
        } else {
            raw.extend(rows.into_iter().flatten());
        }
        raw
    }

    #[test]
    fn versioned_image_layouts_store_rows_and_only_use_saved_dimensions() {
        for (version, header, dimensions) in LAYOUTS {
            let raw = native_raw(version, header, dimensions);
            let image = decode(version, record(version, &raw)).unwrap();
            assert_eq!((image.width, image.height), (2, 3));
            let mut expected = vec![
                0x11, 0x22, 0x33, 0, 0x44, 0x55, 0x66, 207, //
                1, 2, 3, 7, 4, 5, 6, 8, //
                0xb1, 0xb2, 0xb3, 0xb7, 0xb4, 0xb5, 0xb6, 0xb8,
            ];
            if version == 247 {
                for alpha in expected.iter_mut().skip(3).step_by(4) {
                    *alpha = 255;
                }
            }
            assert_eq!(image.rgba, expected, "{version}");
            let written = body(version, &encode(version, &image).unwrap());
            assert_eq!(written.len(), raw.len());
            assert_eq!(&written[..8], &raw[..8]);
            assert_eq!(
                &written[8 + dimensions..16 + dimensions],
                &raw[8 + dimensions..16 + dimensions]
            );
            assert_eq!(&written[8 + header..], &raw[8 + header..], "{version}");
            for (index, byte) in written[8..8 + header].iter().enumerate() {
                if (version, index) == (247, 0x74) {
                    assert_eq!(*byte, 24);
                } else if !(dimensions..dimensions + 8).contains(&index) {
                    assert_eq!(*byte, 0);
                }
            }
        }
    }

    #[test]
    fn image_headers_and_pixel_lengths_are_checked_before_restoration() {
        for (version, header, dimensions) in LAYOUTS {
            let raw = native_raw(version, header, dimensions);
            assert!(decode(version, record(version, &raw)).is_ok());
            let changed = |at: usize, value: u32| {
                let mut raw = raw.clone();
                raw[at..at + 4].copy_from_slice(&value.to_le_bytes());
                raw
            };
            let mut extra = raw.clone();
            extra.push(0);
            for (index, bad) in [
                changed(0, header as u32 - 4),
                changed(0, u32::MAX),
                changed(4, 23),
                changed(4, u32::MAX),
                changed(8 + dimensions, 8193),
                changed(8 + dimensions, 3),
                changed(8 + dimensions, 0),
                changed(12 + dimensions, 0),
                changed(12 + dimensions, 4),
                changed(12 + dimensions, u32::MAX),
                extra,
                raw[..raw.len() - 1].to_vec(),
                raw[..8 + header - 1].to_vec(),
                raw[..7].to_vec(),
                vec![],
            ]
            .iter()
            .enumerate()
            {
                assert!(
                    decode(version, record(version, bad)).is_err(),
                    "{version}: {index}"
                );
            }
        }
        for dimensions in [(0, 1), (8193, 1), (1, u32::MAX), (8192, u32::MAX)] {
            assert!(SavedImage::new(dimensions.0, dimensions.1).is_err());
        }
        let mut image = SavedImage::new(2, 1).unwrap();
        image.rgba.pop();
        assert!(matches!(
            encode(555, &image),
            Err(Fault::Invalid("saved image pixel length"))
        ));
        let image = SavedImage::new(2, 1).unwrap();
        assert!(matches!(encode(499, &image), Err(Fault::Unsupported(_))));
    }

    #[test]
    fn older_readers_refuse_a_pixel_length_that_three_does_not_divide() {
        // One row of two cells takes eight bytes in every version. The older
        // writers store it, and their own LOAD then reports 108110.
        for (version, _, _) in LAYOUTS {
            let saved = encode(version, &SavedImage::new(2, 1).unwrap()).unwrap();
            assert_eq!(
                decode(version, saved).is_ok(),
                !matches!(version, 247 | 290),
                "{version}"
            );
        }
    }
}
