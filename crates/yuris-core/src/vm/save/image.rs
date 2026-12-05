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

fn layout(version: u32) -> Result<(usize, usize), Fault> {
    match version {
        481 => Ok((0x640, 0x78)),
        555 => Ok((0x690, 0x88)),
        _ => Err(Fault::Unsupported("image saves in this script version")),
    }
}

pub(super) fn target<'a>(
    program: &Program<'a>,
    state: &State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<Option<Vec<u8>>, Fault> {
    if input.argument(b"ID").is_none() {
        return Ok(None);
    }
    layout(input.script.header.version)?;
    let name = crate::vm::layer::saved_image_name(program, state, input)?;
    match host.layer(&name, 0, LayerOperation::Query(b"EXIST")) {
        Ok(Some(1)) => Ok(Some(name)),
        Ok(Some(_)) => Err(Fault::Invalid("missing image save/load layer")),
        Ok(None) => Err(Fault::Unsupported("image layer queries")),
        Err(error) => Err(Fault::Host(error)),
    }
}

pub(super) fn encode(version: u32, image: &SavedImage) -> Result<Record, Fault> {
    let (header, dimensions) = layout(version)?;
    let length = pixel_length(image.width, image.height)?;
    if image.rgba.len() != length {
        return Err(Fault::Invalid("saved image pixel length"));
    }
    let mut raw = Vec::new();
    raw.try_reserve_exact(8 + header + length)
        .map_err(Fault::Allocation)?;
    raw.resize(8 + header, 0);
    raw[..4].copy_from_slice(&(header as u32).to_le_bytes());
    raw[4..8].copy_from_slice(&(length as u32).to_le_bytes());
    raw[8 + dimensions..12 + dimensions].copy_from_slice(&image.width.to_le_bytes());
    raw[12 + dimensions..16 + dimensions].copy_from_slice(&image.height.to_le_bytes());
    for rgba in image.rgba.as_chunks::<4>().0 {
        raw.extend([rgba[2], rgba[1], rgba[0], rgba[3]]);
    }
    // The native reader uses only dimensions from the opaque object header.
    Ok(Record {
        kind: 1,
        aux: 1,
        variable: 0,
        raw_length: raw.len() as u32,
        payload: pack(&raw, format::Codec::Zlib)?,
    })
}

pub(super) fn decode(version: u32, record: Record) -> Result<SavedImage, Fault> {
    let (header, dimensions) = layout(version)?;
    let raw = unpack(
        &record.payload,
        record.raw_length as usize,
        format::Codec::Zlib,
    )?;
    let mut bytes = raw.as_slice();
    if take_word(&mut bytes)? as usize != header {
        return Err(Fault::Invalid("saved image header length"));
    }
    let length = take_word(&mut bytes)? as usize;
    let object = take(&mut bytes, header)?;
    let word =
        |at| u32::from_le_bytes([object[at], object[at + 1], object[at + 2], object[at + 3]]);
    let (width, height) = (word(dimensions), word(dimensions + 4));
    if length != pixel_length(width, height)? || bytes.len() != length {
        return Err(Fault::Invalid("saved image pixel length"));
    }
    let mut image = SavedImage::new(width, height).map_err(Fault::Host)?;
    for (rgba, bgra) in image
        .rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(bytes.as_chunks::<4>().0)
    {
        rgba.copy_from_slice(&[bgra[2], bgra[1], bgra[0], bgra[3]]);
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(raw: &[u8]) -> Record {
        Record {
            kind: 1,
            aux: 1,
            variable: 0,
            raw_length: raw.len() as u32,
            payload: pack(raw, format::Codec::Zlib).unwrap(),
        }
    }

    fn native_raw(header: usize, dimensions: usize) -> Vec<u8> {
        let mut raw = vec![0xa5; 8 + header];
        raw[..4].copy_from_slice(&(header as u32).to_le_bytes());
        raw[4..8].copy_from_slice(&8u32.to_le_bytes());
        raw[8 + dimensions..12 + dimensions].copy_from_slice(&2u32.to_le_bytes());
        raw[12 + dimensions..16 + dimensions].copy_from_slice(&1u32.to_le_bytes());
        raw.extend([0x33, 0x22, 0x11, 0, 0x66, 0x55, 0x44, 207]);
        raw
    }

    #[test]
    fn versioned_image_layouts_store_bgra_and_only_use_saved_dimensions() {
        for (version, header, dimensions) in [(481, 0x640, 0x78), (555, 0x690, 0x88)] {
            let raw = native_raw(header, dimensions);
            let image = decode(version, record(&raw)).unwrap();
            assert_eq!((image.width, image.height), (2, 1));
            assert_eq!(image.rgba, [0x11, 0x22, 0x33, 0, 0x44, 0x55, 0x66, 207]);
            let encoded = encode(version, &image).unwrap();
            assert_eq!((encoded.kind, encoded.aux, encoded.variable), (1, 1, 0));
            let written = unpack(
                &encoded.payload,
                encoded.raw_length as usize,
                format::Codec::Zlib,
            )
            .unwrap();
            assert_eq!(&written[..8], &raw[..8]);
            assert_eq!(
                &written[8 + dimensions..16 + dimensions],
                &raw[8 + dimensions..16 + dimensions]
            );
            assert_eq!(&written[8 + header..], &raw[8 + header..]);
            for (index, byte) in written[8..8 + header].iter().enumerate() {
                if !(dimensions..dimensions + 8).contains(&index) {
                    assert_eq!(*byte, 0);
                }
            }
        }
    }

    #[test]
    fn image_headers_and_pixel_lengths_are_checked_before_restoration() {
        for (version, header, dimensions) in [(481, 0x640, 0x78), (555, 0x690, 0x88)] {
            let raw = native_raw(header, dimensions);
            let mut wrong_header = raw.clone();
            wrong_header[..4].copy_from_slice(&(header as u32 - 4).to_le_bytes());
            let mut wrong_length = raw.clone();
            wrong_length[4..8].copy_from_slice(&7u32.to_le_bytes());
            let mut wide = raw.clone();
            wide[8 + dimensions..12 + dimensions].copy_from_slice(&8193u32.to_le_bytes());
            let mut empty = raw.clone();
            empty[12 + dimensions..16 + dimensions].copy_from_slice(&0u32.to_le_bytes());
            let mut extra = raw.clone();
            extra.push(0);
            for bad in [
                wrong_header,
                wrong_length,
                wide,
                empty,
                extra,
                raw[..raw.len() - 1].to_vec(),
            ] {
                assert!(decode(version, record(&bad)).is_err());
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
    }
}
