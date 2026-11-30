//! YSMV frame tables and independently obfuscated JPEG color/alpha planes.

use std::io;
use std::sync::Arc;

use crate::{Bitmap, MAX_FILE_BYTES, dimensions, jpeg};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct YmvInfo {
    pub frames: i32,
    pub width: i32,
    pub height: i32,
    pub fps: i32,
}

#[derive(Clone, Copy)]
struct Frame {
    offset: usize,
    color: usize,
    alpha: usize,
}

struct Source {
    bytes: Vec<u8>,
    info: YmvInfo,
    alpha_mode: i32,
}

fn frame_entry(bytes: &[u8], count: usize, index: usize) -> io::Result<Frame> {
    if index >= count {
        return Err(invalid("frame index is out of range"));
    }
    Ok(Frame {
        offset: dword(bytes, 32 + index * 4)? as usize,
        color: dword(bytes, 32 + (count + index) * 4)? as usize,
        alpha: dword(bytes, 32 + (count * 2 + index) * 4)? as usize,
    })
}

/// Keeps encoded data and at most one decoded frame. Clones share both the
/// source and any already-decoded bitmap, without decoding the whole animation.
#[derive(Clone)]
pub struct Ymv {
    source: Arc<Source>,
    cached: Option<(usize, u32, Bitmap)>,
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("YMV {reason}"))
}

fn dword(bytes: &[u8], offset: usize) -> io::Result<u32> {
    let raw = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| invalid("has a truncated header or frame table"))?;
    Ok(u32::from_le_bytes(raw.try_into().unwrap()))
}

impl Ymv {
    pub fn new(bytes: Vec<u8>) -> io::Result<Self> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(invalid("encoded source exceeds 64 MiB"));
        }
        if bytes.get(..4) != Some(b"YSMV") || bytes.len() < 32 {
            return Err(invalid("has no complete YSMV header"));
        }
        // Native readers do not dispatch on the version or reserved DWORDs.
        let count = dword(&bytes, 8)? as i32;
        if count <= 0 {
            return Err(invalid("has no frames"));
        }
        let count = count as usize;
        let table_end = count
            .checked_mul(12)
            .and_then(|size| size.checked_add(32))
            .filter(|&end| end <= bytes.len())
            .ok_or_else(|| invalid("frame tables exceed the source"))?;
        let info = YmvInfo {
            frames: count as i32,
            width: dword(&bytes, 16)? as i32,
            height: dword(&bytes, 20)? as i32,
            fps: dword(&bytes, 24)? as i32,
        };
        dimensions(i64::from(info.width), i64::from(info.height))?;
        let alpha_mode = dword(&bytes, 12)? as i32;
        for index in 0..count {
            let frame = frame_entry(&bytes, count, index)?;
            if frame.color < 2 || alpha_mode != 0 && frame.alpha < 2 {
                return Err(invalid("has an empty or one-byte JPEG plane"));
            }
            if frame.offset < table_end
                || frame
                    .offset
                    .checked_add(frame.color)
                    .and_then(|end| end.checked_add(frame.alpha))
                    .is_none_or(|end| end > bytes.len())
            {
                return Err(invalid("frame data exceeds the source"));
            }
        }
        Ok(Self {
            source: Arc::new(Source {
                bytes,
                info,
                alpha_mode,
            }),
            cached: None,
        })
    }

    pub fn info(&self) -> YmvInfo {
        self.source.info
    }

    pub fn retained_bytes(&self) -> usize {
        self.source.bytes.capacity()
            + self.cached.as_ref().map_or(0, |(_, _, bitmap)| {
                let (width, height) = bitmap.size();
                width as usize * height as usize * 4
            })
    }

    pub(crate) fn encoded_allocation(&self) -> (*const u8, usize) {
        (self.source.bytes.as_ptr(), self.source.bytes.capacity())
    }

    pub(crate) fn cached_bitmap(&self) -> Option<&Bitmap> {
        self.cached.as_ref().map(|(_, _, bitmap)| bitmap)
    }

    fn plane(&self, frame: usize, alpha: bool) -> io::Result<Vec<u8>> {
        let entry = frame_entry(&self.source.bytes, self.info().frames as usize, frame)?;
        let (offset, length) = if alpha {
            (entry.offset + entry.color, entry.alpha)
        } else {
            (entry.offset, entry.color)
        };
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(length).map_err(io::Error::other)?;
        bytes.extend_from_slice(&self.source.bytes[offset..offset + length]);
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte ^= 0x10 + (index & 15) as u8;
        }
        Ok(bytes)
    }

    /// Reads only the selected color header. Text hosts need the JPEG's actual
    /// dimensions too, even if the container header claims a different size.
    pub fn frame_size(&self, frame: usize) -> io::Result<(i64, i64)> {
        let bytes = self.plane(frame, false)?;
        let (width, height, _) = jpeg::header_size(&bytes)?;
        Ok((i64::from(width), i64::from(height)))
    }

    pub fn frame(&mut self, frame: usize, version: u32) -> io::Result<Bitmap> {
        if let Some((index, build, bitmap)) = &self.cached
            && (*index, *build) == (frame, version)
        {
            return Ok(bitmap.clone());
        }
        let color = self.plane(frame, false)?;
        let mut pixels = jpeg::decode(&color, Some(version))?;
        if self.source.alpha_mode != 0 {
            let alpha = self.plane(frame, true)?;
            let (_, _, channels) = jpeg::header_size(&alpha)?;
            if channels != 1 {
                // The native wrapper finishes without reading these scanlines,
                // which enters the JPEG error path instead of ignoring the mask.
                return Err(invalid("alpha JPEG is not grayscale"));
            }
            let mask = jpeg::decode(&alpha, Some(version))?;
            if pixels.dimensions() != mask.dimensions() {
                return Err(invalid("alpha dimensions differ from the color plane"));
            }
            for (pixel, alpha) in pixels.pixels_mut().zip(mask.pixels()) {
                pixel[3] = alpha[0];
            }
        }
        // A nonzero mode decodes alpha, but only exactly 1 marks the bitmap.
        let bitmap = Bitmap::with_native_alpha(pixels, self.source.alpha_mode == 1);
        self.cached = Some((frame, version, bitmap.clone()));
        Ok(bitmap)
    }
}

#[cfg(test)]
mod tests;
