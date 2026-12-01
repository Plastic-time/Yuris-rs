//! Decode-only Media Foundation Source Reader bindings. Vtable slots follow
//! Microsoft SDK mfobjects.h and mfreadwrite.h. All COM pointers stay on the
//! opening thread; the IStream adapter alone is synchronized for MF workers.
use std::ffi::c_void;
use std::io;
use std::marker::PhantomData;
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::core::{GUID, w};

use super::bits::invalid;
use super::diagnostics::Diagnostics;
use super::reader::Input;
use super::video::zeroed;
use super::{
    AudioBlock, AudioFormat, ColorMatrix, ColorRange, DecodeError, FailureClass, FrameTiming,
    MediaTime, MovieMetadata, Ratio, TimestampOrigin, VideoAperture, VideoFormat, VideoFrame,
};

mod guids;
mod stream;
#[cfg(test)]
mod tests;
use guids::*;

type Raw = *mut c_void;
type Hr = i32;
const VIDEO: u32 = 0xffff_fffc;
const AUDIO: u32 = 0xffff_fffd;
const ALL: u32 = 0xffff_fffe;
const SOURCE: u32 = 0xffff_ffff;
const NO_STREAM: Hr = 0xc00d36b3_u32 as Hr;
const NO_ATTRIBUTE: Hr = 0xc00d36e6_u32 as Hr;
const NULL_GUID: GUID = guid(0);
const VIDEO_GUID: GUID = guid(0x7364697600000010800000aa00389b71);
const AUDIO_GUID: GUID = guid(0x7364756100000010800000aa00389b71);
const NV12: GUID = media_guid(u32::from_le_bytes(*b"NV12"));
const FLOAT: GUID = media_guid(3);
const IID_2D_BUFFER2: GUID = guid(0x33ae5ea64316436f8dddd73d22f829ec);

fn same_guid(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

const fn media_guid(code: u32) -> GUID {
    guid(((code as u128) << 96) | 0x00000010800000aa00389b71)
}

fn check(hr: Hr, operation: &'static str) -> io::Result<()> {
    if hr >= 0 {
        return Ok(());
    }
    let kind = match hr as u32 {
        0xc00d5212 | 0xc00d36b4 | 0xc00d36c4 => io::ErrorKind::Unsupported,
        0xc00d36be => io::ErrorKind::InvalidData,
        _ => io::ErrorKind::Other,
    };
    Err(io::Error::new(
        kind,
        format!("{operation}: HRESULT 0x{:08x}", hr as u32),
    ))
}

struct VideoLayout {
    format: VideoFormat,
    stride: i32,
}

fn audio_format(media: &Com) -> io::Result<AudioFormat> {
    if !same_guid(&media.guid(&MF_MT_SUBTYPE)?, &FLOAT) {
        return Err(invalid("system audio output is not float"));
    }
    let rate = media
        .u32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?
        .ok_or_else(|| invalid("missing audio rate"))?;
    let channels = media
        .u32(&MF_MT_AUDIO_NUM_CHANNELS)?
        .ok_or_else(|| invalid("missing audio channels"))?;
    if rate == 0 || channels == 0 || channels > 32 {
        return Err(invalid("invalid system audio format"));
    }
    Ok(AudioFormat {
        sample_rate: rate,
        channels: channels as u16,
    })
}

struct DurationFormat {
    frame: Option<MediaTime>,
    audio: Option<AudioFormat>,
}
impl VideoLayout {
    fn parse(media: &Com) -> io::Result<Self> {
        if !same_guid(&media.guid(&MF_MT_SUBTYPE)?, &NV12) {
            return Err(invalid("system video output is not NV12"));
        }
        let size = media
            .u64(&MF_MT_FRAME_SIZE)?
            .ok_or_else(|| invalid("missing video dimensions"))?;
        let (width, height) = ((size >> 32) as u32, size as u32);
        let rate = media
            .u64(&MF_MT_FRAME_RATE)?
            .and_then(|rate| Ratio::new((rate >> 32) as u32, rate as u32).ok());
        let aspect = media
            .u64(&MF_MT_PIXEL_ASPECT_RATIO)?
            .filter(|&aspect| aspect >> 32 != 0 && aspect as u32 != 0)
            .unwrap_or((1_u64 << 32) | 1);
        let matrix = match media
            .u32(&MF_MT_YUV_MATRIX)?
            .filter(|&v| v != 0)
            .unwrap_or(2)
        {
            1 => ColorMatrix::Bt709,
            2 => ColorMatrix::Bt601,
            3 => ColorMatrix::Smpte240,
            value => ColorMatrix::Other(value),
        };
        let range = match media
            .u32(&MF_MT_VIDEO_NOMINAL_RANGE)?
            .filter(|&v| v != 0)
            .unwrap_or(2)
        {
            1 => ColorRange::Full,
            2 => ColorRange::Limited,
            value => ColorRange::Other(value),
        };
        let mut aperture = None;
        let keys = if media.u32(&MF_MT_PAN_SCAN_ENABLED)?.unwrap_or(0) != 0 {
            [
                &MF_MT_PAN_SCAN_APERTURE,
                &MF_MT_MINIMUM_DISPLAY_APERTURE,
                &MF_MT_GEOMETRIC_APERTURE,
            ]
        } else {
            [
                &MF_MT_MINIMUM_DISPLAY_APERTURE,
                &MF_MT_GEOMETRIC_APERTURE,
                &MF_MT_GEOMETRIC_APERTURE,
            ]
        };
        for key in keys {
            type Blob = unsafe extern "system" fn(Raw, *const GUID, *mut u8, u32, *mut u32) -> Hr;
            let mut bytes = [0; 16];
            let mut count = 0;
            // SAFETY: IMFAttributes::GetBlob slot 15 receives a live media type and a writable 16-byte stack buffer.
            let hr = unsafe {
                media.slot::<Blob>(15)(media.raw(), key, bytes.as_mut_ptr(), 16, &mut count)
            };
            if hr == NO_ATTRIBUTE {
                continue;
            }
            check(hr, "GetBlob(aperture)")?;
            if count != 16 {
                return Err(invalid("invalid video aperture size"));
            }
            aperture = Some(parse_aperture(&bytes, width, height)?);
            break;
        }
        let format = VideoFormat {
            width,
            height,
            sample_aspect_ratio: Ratio::new((aspect >> 32) as u32, aspect as u32)?,
            frame_rate: rate,
            frame_rate_code: None,
            matrix,
            range,
            aperture,
        };
        let stride = media
            .u32(&MF_MT_DEFAULT_STRIDE)?
            .map(|v| v as i32)
            .unwrap_or_else(|| width as i32);
        frame_bytes(width, height)?;
        Ok(Self { format, stride })
    }
}

fn parse_aperture(bytes: &[u8; 16], width: u32, height: u32) -> io::Result<VideoAperture> {
    let coordinate = |i| {
        i32::from(i16::from_le_bytes([bytes[i + 2], bytes[i + 3]])) * 65536
            + i32::from(u16::from_le_bytes([bytes[i], bytes[i + 1]]))
    };
    let x = coordinate(0);
    let y = coordinate(4);
    let w = i32::from_le_bytes(bytes[8..12].try_into().unwrap());
    let h = i32::from_le_bytes(bytes[12..16].try_into().unwrap());
    if x < 0
        || y < 0
        || w <= 0
        || h <= 0
        || i64::from(x) + i64::from(w) * 65536 > i64::from(width) * 65536
        || i64::from(y) + i64::from(h) * 65536 > i64::from(height) * 65536
    {
        return Err(invalid("video aperture exceeds its surface"));
    }
    Ok(VideoAperture {
        x_16: x,
        y_16: y,
        width: w as u32,
        height: h as u32,
    })
}

fn frame_bytes(width: u32, height: u32) -> io::Result<(usize, usize)> {
    let w = width as usize;
    let h = height as usize;
    let y = w
        .checked_mul(h)
        .ok_or_else(|| invalid("video plane overflow"))?;
    let chroma = w
        .div_ceil(2)
        .checked_mul(h.div_ceil(2))
        .ok_or_else(|| invalid("chroma plane overflow"))?;
    if w == 0
        || h == 0
        || chroma
            .checked_mul(2)
            .and_then(|n| y.checked_add(n))
            .is_none_or(|n| n > 32 * 1024 * 1024 - 256 * 1024)
    {
        return Err(invalid("system video work buffers exceed 64 MiB"));
    }
    Ok((y, chroma))
}

struct Locked {
    buffer: Com,
    pointer: NonNull<u8>,
    length: usize,
    pitch: i32,
    y_offset: usize,
}
impl Locked {
    fn new(buffer: Com, video: Option<&VideoLayout>) -> io::Result<Self> {
        if let Some(layout) = video {
            if let Ok(two_d) = buffer.query(&IID_2D_BUFFER2) {
                type Lock = unsafe extern "system" fn(
                    Raw,
                    u32,
                    *mut *mut u8,
                    *mut i32,
                    *mut *mut u8,
                    *mut u32,
                ) -> Hr;
                let mut scan = ptr::null_mut();
                let mut start = ptr::null_mut();
                let mut pitch = 0;
                let mut length = 0;
                // SAFETY: IMF2DBuffer2::Lock2DSize slot 10 receives live query ownership and writable output pointers; the guard balances the lock.
                let hr = unsafe {
                    two_d.slot::<Lock>(10)(
                        two_d.raw(),
                        1,
                        &mut scan,
                        &mut pitch,
                        &mut start,
                        &mut length,
                    )
                };
                if hr >= 0 {
                    let mut result = Self {
                        buffer: two_d,
                        pointer: NonNull::new(start).unwrap_or_else(NonNull::dangling),
                        length: length as usize,
                        pitch,
                        y_offset: 0,
                    };
                    if start.is_null() || scan.is_null() || length as usize > 64 * 1024 * 1024 {
                        return Err(invalid("invalid locked video surface"));
                    }
                    result.y_offset = (scan as usize)
                        .checked_sub(start as usize)
                        .filter(|&n| n < length as usize)
                        .ok_or_else(|| invalid("video scanline is outside the locked surface"))?;
                    return Ok(result);
                }
            }
            let _ = layout;
        }
        type Lock = unsafe extern "system" fn(Raw, *mut *mut u8, *mut u32, *mut u32) -> Hr;
        let mut pointer = ptr::null_mut();
        let mut maximum = 0;
        let mut length = 0;
        check(
            // SAFETY: IMFMediaBuffer::Lock slot 3 receives live buffer ownership and stack output pointers; the guard balances the lock.
            unsafe {
                buffer.slot::<Lock>(3)(buffer.raw(), &mut pointer, &mut maximum, &mut length)
            },
            "IMFMediaBuffer::Lock",
        )?;
        let pitch = video.map_or(0, |v| v.stride);
        let mut result = Self {
            buffer,
            pointer: NonNull::new(pointer).unwrap_or_else(NonNull::dangling),
            length: length as usize,
            pitch,
            y_offset: 0,
        };
        if length > maximum
            || maximum as usize > 64 * 1024 * 1024
            || (length != 0 && pointer.is_null())
        {
            return Err(invalid("invalid locked media buffer"));
        }
        if let Some(video) = video
            && pitch < 0
        {
            result.y_offset = (i64::from(pitch).unsigned_abs() as usize)
                .checked_mul(video.format.height.saturating_sub(1) as usize)
                .ok_or_else(|| invalid("negative stride overflow"))?;
        }
        Ok(result)
    }
    fn bytes(&self) -> &[u8] {
        // Lock/Lock2DSize supplied this accessible allocation. Its length was
        // bounded above; the guard keeps it locked until this borrow ends.
        // SAFETY: The successful lock grants this bounded allocation; this guard keeps the allocation locked throughout the borrow.
        unsafe { std::slice::from_raw_parts(self.pointer.as_ptr(), self.length) }
    }
}
impl Drop for Locked {
    fn drop(&mut self) {
        type Unlock = unsafe extern "system" fn(Raw) -> Hr;
        // SAFETY: Slot 4 is Unlock or Unlock2D on the interface that acquired this guard; the owned reference is still live.
        unsafe {
            self.buffer.slot::<Unlock>(4)(self.buffer.raw());
        }
    }
}

fn nv12_frame(
    data: &[u8],
    layout: &VideoLayout,
    y_offset: usize,
    pitch: i32,
    timing: FrameTiming,
) -> io::Result<VideoFrame> {
    let format = &layout.format;
    let (y_bytes, c_bytes) = frame_bytes(format.width, format.height)?;
    let w = format.width as usize;
    let h = format.height as usize;
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    let absolute = i64::from(pitch).unsigned_abs() as usize;
    if absolute < 2 * cw {
        return Err(invalid("NV12 stride is shorter than a row"));
    }
    let base = if pitch < 0 {
        y_offset.checked_sub(
            (h - 1)
                .checked_mul(absolute)
                .ok_or_else(|| invalid("NV12 stride overflow"))?,
        )
    } else {
        Some(y_offset)
    }
    .ok_or_else(|| invalid("NV12 row starts outside the surface"))?;
    let uv_offset = base
        .checked_add(
            absolute
                .checked_mul(h)
                .ok_or_else(|| invalid("NV12 plane overflow"))?,
        )
        .and_then(|n| {
            n.checked_add(if pitch < 0 {
                (ch - 1).checked_mul(absolute)?
            } else {
                0
            })
        })
        .ok_or_else(|| invalid("NV12 plane overflow"))?;
    let row = |start: usize, y: usize, width: usize| -> io::Result<&[u8]> {
        let offset = usize::try_from(start as i128 + y as i128 * i128::from(pitch))
            .map_err(|_| invalid("NV12 row is outside the surface"))?;
        let end = offset
            .checked_add(width)
            .ok_or_else(|| invalid("NV12 row overflow"))?;
        data.get(offset..end)
            .ok_or_else(|| invalid("truncated NV12 plane"))
    };
    // Validate both final row domains before allocating any plane.
    row(y_offset, 0, w)?;
    row(y_offset, h - 1, w)?;
    row(uv_offset, 0, 2 * cw)?;
    row(uv_offset, ch - 1, 2 * cw)?;
    let mut y = zeroed(y_bytes)?;
    let mut cb = zeroed(c_bytes)?;
    let mut cr = zeroed(c_bytes)?;
    for i in 0..h {
        y[i * w..][..w].copy_from_slice(row(y_offset, i, w)?);
    }
    for i in 0..ch {
        for (x, pair) in row(uv_offset, i, 2 * cw)?
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
        {
            cb[i * cw + x] = pair[0];
            cr[i * cw + x] = pair[1];
        }
    }
    Ok(VideoFrame {
        width: format.width,
        height: format.height,
        stride: w,
        chroma_stride: cw,
        y,
        cb,
        cr,
        aspect_ratio_code: 0,
        frame_rate_code: 0,
        temporal_reference: 0,
        picture_type: 0,
        offset: 0,
        damaged: false,
        timing,
        format: format.clone(),
        covered: Vec::new(),
    })
}

fn contiguous(sample: &Com) -> io::Result<Com> {
    type Convert = unsafe extern "system" fn(Raw, *mut Raw) -> Hr;
    // SAFETY: IMFSample::ConvertToContiguousBuffer slot 41 writes an owned reference into the initialized out pointer.
    Com::create("ConvertToContiguousBuffer", |out| unsafe {
        sample.slot::<Convert>(41)(sample.raw(), out)
    })
}

fn sample_duration(sample: &Com) -> io::Result<Option<MediaTime>> {
    type Get = unsafe extern "system" fn(Raw, *mut i64) -> Hr;
    let mut value = 0;
    // SAFETY: IMFSample::GetSampleDuration slot 37 writes to a valid i64 while sample ownership remains live.
    let hr = unsafe { sample.slot::<Get>(37)(sample.raw(), &mut value) };
    if hr < 0 || value <= 0 {
        return Ok(None);
    }
    Ok(Some(MediaTime::new(value, 10_000_000)?))
}

impl Reader {
    fn probe_end(&mut self) -> io::Result<Option<MediaTime>> {
        let mut first: Option<MediaTime> = None;
        let mut end = None;
        let mut complete = true;
        let mut fallback: Vec<(u32, DurationFormat)> = Vec::new();
        loop {
            let sample = match self.sample() {
                Ok(Some(sample)) => sample,
                // Playback reaches the damage too and ends there.
                Err(_) if end.is_some() && complete => return Ok(end),
                result => match result? {
                    Some(sample) => sample,
                    None => break,
                },
            };
            let time = self.timing(&sample)?.pts;
            first = Some(first.map_or(time, |first| first.min(time)));
            if std::mem::take(&mut self.format_changed) {
                fallback.clear();
            }
            let index = if let Some(index) = fallback
                .iter()
                .position(|(id, _)| *id == self.actual_stream)
            {
                index
            } else {
                if fallback.len() == 32 {
                    return Err(invalid("too many ASF streams"));
                }
                let media = self.type_for(self.actual_stream)?;
                let frame = media
                    .u64(&MF_MT_FRAME_RATE)?
                    .filter(|&r| r as u32 != 0 && r >> 32 != 0)
                    .map(|r| MediaTime::new(i64::from(r as u32), r >> 32))
                    .transpose()?;
                let audio = if same_guid(&media.guid(&MF_MT_SUBTYPE)?, &FLOAT) {
                    Some(audio_format(&media)?)
                } else {
                    None
                };
                fallback.push((self.actual_stream, DurationFormat { frame, audio }));
                fallback.len() - 1
            };
            let format = &fallback[index].1;
            let duration = if let Some(audio) = &format.audio {
                let buffer = Locked::new(contiguous(&sample)?, None)?;
                let bytes_per_frame = 4 * usize::from(audio.channels);
                if buffer.length > 4 * 1024 * 1024 || buffer.length % bytes_per_frame != 0 {
                    return Err(invalid("invalid duration audio block"));
                }
                Some(MediaTime::new(
                    (buffer.length / bytes_per_frame) as i64,
                    u64::from(audio.sample_rate),
                )?)
            } else {
                format.frame.or(sample_duration(&sample)?)
            };
            if let Some(duration) = duration {
                let next = time.add_units(duration.ticks(), duration.rate())?;
                end = Some(end.map_or(next, |old: MediaTime| old.max(next)));
                self.next_time = next;
            } else {
                complete = false;
            }
        }
        if !complete {
            type Get = unsafe extern "system" fn(Raw, u32, *const GUID, *mut PROPVARIANT) -> Hr;
            let mut value = Variant(PROPVARIANT::default());
            // SAFETY: IMFSourceReader::GetPresentationAttribute slot 12 writes an initialized PROPVARIANT; Variant clears any returned allocation.
            let hr = unsafe {
                self.reader.slot::<Get>(12)(
                    self.reader.raw(),
                    SOURCE,
                    &MF_PD_DURATION,
                    &mut value.0,
                )
            };
            // SAFETY: PROPVARIANT has a common vt discriminator, initialized before the COM call and readable for every active variant.
            if hr >= 0 && unsafe { value.0.Anonymous.Anonymous.vt } == 21 {
                // SAFETY: The preceding successful result and VT_UI8 discriminator select the uhVal union field.
                let ticks = i64::try_from(unsafe { value.0.Anonymous.Anonymous.Anonymous.uhVal })
                    .map_err(|_| invalid("ASF duration overflow"))?;
                // The declared duration counts from the first sample.
                let total = first.unwrap_or_default().add_units(ticks, 10_000_000)?;
                end = Some(end.map_or(total, |old| old.max(total)));
            } else {
                end = None;
            }
        }
        Ok(end)
    }

    /// Reads the file to its end. This reader cannot play afterwards.
    fn probe_movie_end(&mut self, video: bool, audio: bool) -> io::Result<Option<MediaTime>> {
        type Select = unsafe extern "system" fn(Raw, u32, i32) -> Hr;
        let select = |stream, enabled| {
            // SAFETY: IMFSourceReader::SetStreamSelection slot 4 borrows this live reader with SDK stream indices.
            check(
                unsafe { self.reader.slot::<Select>(4)(self.reader.raw(), stream, enabled) },
                "SetStreamSelection(duration)",
            )
        };
        select(ALL, 0)?;
        if video {
            select(VIDEO, 1)?;
        }
        if audio {
            select(AUDIO, 1)?;
        }
        // Compressed ASF durations are millisecond-quantized. Audio output
        // lengths give exact sample periods without decoding the video.
        if audio {
            self.configure_output(AUDIO)?;
        }
        self.expected_eos = u8::from(video) + u8::from(audio);
        self.stream = ALL; // MF_SOURCE_READER_ANY_STREAM has the same SDK value.
        self.probe_end()
    }

    fn video_frame(&mut self) -> io::Result<Option<Arc<VideoFrame>>> {
        let Some(sample) = self.sample()? else {
            return Ok(None);
        };
        let timing = self.timing(&sample)?;
        let layout = self
            .video
            .as_ref()
            .ok_or_else(|| invalid("missing system video format"))?;
        if let Some(target) = self.playback_target {
            super::PlaybackStorage::new((layout.format.width, layout.format.height), target)?;
        }
        let buffer = Locked::new(contiguous(&sample)?, Some(layout))?;
        let frame = nv12_frame(
            buffer.bytes(),
            layout,
            buffer.y_offset,
            buffer.pitch,
            timing,
        )?;
        let duration = match frame.format.frame_rate {
            Some(rate) => Some(MediaTime::new(
                i64::from(rate.denominator()),
                u64::from(rate.numerator()),
            )?),
            None => sample_duration(&sample)?,
        }
        .unwrap_or_default();
        self.next_time = timing.pts.add_units(duration.ticks(), duration.rate())?;
        Ok(Some(Arc::new(frame)))
    }
    fn audio_block(&mut self) -> io::Result<Option<AudioBlock>> {
        let Some(sample) = self.sample()? else {
            return Ok(None);
        };
        let timing = self.timing(&sample)?;
        let format = self
            .audio
            .as_ref()
            .ok_or_else(|| invalid("missing system audio format"))?;
        let buffer = Locked::new(contiguous(&sample)?, None)?;
        let data = buffer.bytes();
        let limit = if self.playback_target.is_some() {
            1024 * 1024
        } else {
            4 * 1024 * 1024
        };
        if data.len() > limit || data.len() % (4 * usize::from(format.channels)) != 0 {
            return Err(invalid("invalid float audio block length"));
        }
        let mut samples = zeroed(data.len() / 4)?;
        for (sample, bytes) in samples.iter_mut().zip(data.as_chunks::<4>().0) {
            *sample = f32::from_le_bytes(*bytes);
            if !sample.is_finite() {
                return Err(invalid("system audio output is not finite"));
            }
        }
        self.next_time = timing.pts.add_units(
            (samples.len() / usize::from(format.channels)) as i64,
            u64::from(format.sample_rate),
        )?;
        Ok(Some(AudioBlock {
            sample_rate: format.sample_rate,
            channels: format.channels,
            samples,
            offset: 0,
            timing,
            damaged: false,
        }))
    }
}

pub(super) struct AsfMovie {
    video: Option<Reader>,
    audio: Option<Reader>,
    first_video: Option<Arc<VideoFrame>>,
    first_audio: Option<AudioBlock>,
}
impl AsfMovie {
    pub(super) fn open(
        video: Input,
        audio: Input,
        full: bool,
        diagnostics: &Diagnostics,
        target: Option<(u32, u32)>,
    ) -> io::Result<(Self, MovieMetadata)> {
        let runtime = Runtime::new()?;
        let video = stream::Source::new(video)?;
        let audio = stream::Source::new(audio)?;
        let inputs = [video.clone(), audio.clone()];
        // A track that cannot be decoded leaves the other one playable.
        let video = Reader::start(video, VIDEO, runtime.clone(), Reader::video_frame, target);
        let audio = Reader::start(audio, AUDIO, runtime, Reader::audio_block, target);
        let failure = [&video.as_ref().err(), &audio.as_ref().err()]
            .into_iter()
            .flatten()
            .next()
            .map(|error| io::Error::new(error.kind(), error.to_string()));
        if inputs[0].failed() && !matches!(video, Ok(Some(_)))
            || inputs[1].failed() && !matches!(audio, Ok(Some(_)))
        {
            return Err(failure.unwrap_or_else(|| io::Error::other("movie input failed")));
        }
        if let Err(error) = &video {
            diagnostics.unavailable(true, &error.to_string());
        }
        if let Err(error) = &audio {
            diagnostics.unavailable(false, &error.to_string());
        }
        let (video, first_video) = video.ok().flatten().unzip();
        let (audio, first_audio) = audio.ok().flatten().unzip();
        let start = first_video
            .as_ref()
            .map(|v| v.timing.pts)
            .into_iter()
            .chain(first_audio.as_ref().map(|a| a.timing.pts))
            .min()
            .ok_or_else(|| {
                failure.unwrap_or_else(|| invalid("ASF contains no decoded access units"))
            })?;
        let metadata = MovieMetadata {
            video: video
                .as_ref()
                .and_then(|v: &Reader| v.video.as_ref().map(|v| v.format.clone())),
            audio: audio.as_ref().and_then(|a: &Reader| a.audio.clone()),
            start,
            duration: None,
        };
        let mut movie = Self {
            video,
            audio,
            first_video,
            first_audio,
        };
        let duration = match full.then(|| movie.scan_duration(start)) {
            Some(Err(error)) if inputs.iter().any(stream::Source::failed) => return Err(error),
            // A file that cannot be scanned to its end can still be played.
            result => result.and_then(Result::ok).flatten(),
        };
        Ok((
            movie,
            MovieMetadata {
                duration,
                ..metadata
            },
        ))
    }
    pub(super) fn next_video(&mut self) -> Result<Option<Arc<VideoFrame>>, DecodeError> {
        if self.first_video.is_some() {
            return Ok(self.first_video.take());
        }
        let Some(video) = &mut self.video else {
            return Ok(None);
        };
        video.video_frame().map_err(|error| {
            video.ended = true;
            DecodeError::new(FailureClass::Fatal, error)
        })
    }
    pub(super) fn scan_duration(&mut self, start: MediaTime) -> io::Result<Option<MediaTime>> {
        let end = if let Some(template) = self.video.as_ref().or(self.audio.as_ref()) {
            let mut reader = Reader::from_source(
                template.source.clone(),
                template.stream,
                template._runtime.clone(),
            )?
            .ok_or_else(|| invalid("ASF stream disappeared during duration scan"))?;
            template.source.set_failed(false);
            let end = reader.probe_movie_end(self.video.is_some(), self.audio.is_some())?;
            if template.source.failed() {
                return Err(io::Error::other("movie input failed"));
            }
            end
        } else {
            None
        };
        end.map(|end| end.checked_sub(start)).transpose()
    }
    pub(super) fn next_audio(&mut self) -> Result<Option<AudioBlock>, DecodeError> {
        if self.first_audio.is_some() {
            return Ok(self.first_audio.take());
        }
        let Some(audio) = &mut self.audio else {
            return Ok(None);
        };
        audio.audio_block().map_err(|error| {
            audio.ended = true;
            DecodeError::new(FailureClass::Fatal, error)
        })
    }
    pub(super) fn rewind(&mut self) -> io::Result<()> {
        self.first_video = None;
        self.first_audio = None;
        if let Some(video) = &mut self.video {
            video.rewind()?;
        }
        if let Some(audio) = &mut self.audio {
            audio.rewind()?;
        }
        Ok(())
    }
}

struct Com {
    pointer: NonNull<c_void>,
    _thread: PhantomData<Rc<()>>,
}
impl Com {
    unsafe fn owned(pointer: Raw) -> Self {
        Self {
            pointer: NonNull::new(pointer).expect("owned COM reference is non-null"),
            _thread: PhantomData,
        }
    }
    fn raw(&self) -> Raw {
        self.pointer.as_ptr()
    }
    // Only SDK-defined interface/slot/signature combinations below call this.
    unsafe fn slot<T: Copy>(&self, index: usize) -> T {
        // SAFETY: Every Com owns a non-null SDK COM interface whose first word is its valid vtable for the reference lifetime.
        let table = unsafe { *(self.raw().cast::<*const usize>()) };
        // SAFETY: The caller supplies an SDK slot belonging to this interface; that vtable entry is valid for its lifetime.
        let address = unsafe { *table.add(index) };
        assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<usize>());
        // SAFETY: The caller supplies the exact SDK function signature for this entry; the size assertion checks pointer width.
        unsafe { std::mem::transmute_copy(&address) }
    }
    fn create(operation: &'static str, call: impl FnOnce(*mut Raw) -> Hr) -> io::Result<Self> {
        let mut pointer = ptr::null_mut();
        let hr = call(&mut pointer);
        check(hr, operation)?;
        NonNull::new(pointer)
            // SAFETY: A successful SDK call stores one owned reference in its non-null interface output. Nothing is owned after a failure.
            .map(|_| unsafe { Self::owned(pointer) })
            .ok_or_else(|| invalid("system returned a null COM object"))
    }
    fn query(&self, iid: &GUID) -> io::Result<Self> {
        type Call = unsafe extern "system" fn(Raw, *const GUID, *mut Raw) -> Hr;
        // SAFETY: IUnknown::QueryInterface slot 0 borrows a valid IID and writes an owned reference to the initialized out pointer.
        Self::create("QueryInterface", |out| unsafe {
            self.slot::<Call>(0)(self.raw(), iid, out)
        })
    }
    fn u32(&self, key: &GUID) -> io::Result<Option<u32>> {
        type Call = unsafe extern "system" fn(Raw, *const GUID, *mut u32) -> Hr;
        let mut value = 0;
        // SAFETY: IMFAttributes::GetUINT32 slot 7 borrows a valid key and writes to a live u32 stack value.
        let hr = unsafe { self.slot::<Call>(7)(self.raw(), key, &mut value) };
        if hr == NO_ATTRIBUTE {
            return Ok(None);
        }
        check(hr, "GetUINT32")?;
        Ok(Some(value))
    }
    fn u64(&self, key: &GUID) -> io::Result<Option<u64>> {
        type Call = unsafe extern "system" fn(Raw, *const GUID, *mut u64) -> Hr;
        let mut value = 0;
        // SAFETY: IMFAttributes::GetUINT64 slot 8 borrows a valid key and writes to a live u64 stack value.
        let hr = unsafe { self.slot::<Call>(8)(self.raw(), key, &mut value) };
        if hr == NO_ATTRIBUTE {
            return Ok(None);
        }
        check(hr, "GetUINT64")?;
        Ok(Some(value))
    }
    fn guid(&self, key: &GUID) -> io::Result<GUID> {
        type Call = unsafe extern "system" fn(Raw, *const GUID, *mut GUID) -> Hr;
        let mut value = NULL_GUID;
        check(
            // SAFETY: IMFAttributes::GetGUID slot 10 borrows a valid key and writes to a live GUID stack value.
            unsafe { self.slot::<Call>(10)(self.raw(), key, &mut value) },
            "GetGUID",
        )?;
        Ok(value)
    }
    fn set_u32(&self, key: &GUID, value: u32) -> io::Result<()> {
        type Call = unsafe extern "system" fn(Raw, *const GUID, u32) -> Hr;
        check(
            // SAFETY: IMFAttributes::SetUINT32 slot 21 borrows the live attribute interface and key for this call.
            unsafe { self.slot::<Call>(21)(self.raw(), key, value) },
            "SetUINT32",
        )
    }
    fn set_guid(&self, key: &GUID, value: &GUID) -> io::Result<()> {
        type Call = unsafe extern "system" fn(Raw, *const GUID, *const GUID) -> Hr;
        check(
            // SAFETY: IMFAttributes::SetGUID slot 24 borrows live interface, key and GUID values for this call.
            unsafe { self.slot::<Call>(24)(self.raw(), key, value) },
            "SetGUID",
        )
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        type Release = unsafe extern "system" fn(Raw) -> u32;
        // SAFETY: This guard owns exactly one reference to this live IUnknown; slot 2 releases it once.
        unsafe {
            self.slot::<Release>(2)(self.raw());
        }
    }
}

struct Library(HMODULE);
impl Library {
    fn open(name: *const u16) -> io::Result<Self> {
        // SAFETY: All callers pass static NUL-terminated UTF-16 names; the restricted load owns the returned system module handle.
        let module = unsafe { LoadLibraryExW(name, ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "system Media Foundation is unavailable",
            ));
        }
        Ok(Self(module))
    }
    unsafe fn function<T: Copy>(&self, name: &'static [u8]) -> io::Result<T> {
        // SAFETY: The module remains loaded and the caller supplies a static NUL-terminated SDK export name.
        let Some(function) = (unsafe { GetProcAddress(self.0, name.as_ptr()) }) else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "system Media Foundation entry point is unavailable",
            ));
        };
        assert_eq!(std::mem::size_of::<T>(), std::mem::size_of_val(&function));
        // SAFETY: The caller supplies the matching SDK export signature; the size assertion checks function pointer width.
        Ok(unsafe { std::mem::transmute_copy(&function) })
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: This guard owns the successful LoadLibraryExW handle and releases it once after its function pointers are unused.
        unsafe {
            FreeLibrary(self.0);
        }
    }
}

struct Api {
    startup: unsafe extern "system" fn(u32, u32) -> Hr,
    shutdown: unsafe extern "system" fn() -> Hr,
    attributes: unsafe extern "system" fn(*mut Raw, u32) -> Hr,
    media_type: unsafe extern "system" fn(*mut Raw) -> Hr,
    byte_stream: unsafe extern "system" fn(Raw, *mut Raw) -> Hr,
    reader: unsafe extern "system" fn(Raw, Raw, *mut Raw) -> Hr,
    _platform: Library,
    _readwrite: Library,
}
impl Api {
    fn load() -> io::Result<Self> {
        let platform = Library::open(w!("mfplat.dll"))?;
        let readwrite = Library::open(w!("mfreadwrite.dll"))?;
        // Each signature is the corresponding SDK STDAPI declaration.
        // SAFETY: Each export signature matches its SDK declaration, and the containing Api retains both DLLs until after shutdown.
        unsafe {
            Ok(Self {
                startup: platform.function(b"MFStartup\0")?,
                shutdown: platform.function(b"MFShutdown\0")?,
                attributes: platform.function(b"MFCreateAttributes\0")?,
                media_type: platform.function(b"MFCreateMediaType\0")?,
                byte_stream: platform.function(b"MFCreateMFByteStreamOnStream\0")?,
                reader: readwrite.function(b"MFCreateSourceReaderFromByteStream\0")?,
                _platform: platform,
                _readwrite: readwrite,
            })
        }
    }
}
struct Runtime {
    api: Api,
    initialized: bool,
    started: bool,
}
impl Runtime {
    fn new() -> io::Result<Rc<Self>> {
        let api = Api::load()?;
        // SAFETY: COM initialization takes no caller allocation; Runtime balances successful initialization on this same thread.
        let hr = unsafe { CoInitializeEx(ptr::null(), 0) }; // COINIT_MULTITHREADED
        let initialized = hr >= 0;
        // An already initialized STA is also supported; its owner retains
        // responsibility for CoUninitialize. No COM object crosses threads.
        if hr != 0x80010106_u32 as i32 {
            check(hr, "CoInitializeEx")?;
        }
        let mut runtime = Self {
            api,
            initialized,
            started: false,
        };
        check(
            // SAFETY: The loaded MFStartup signature is exact; Runtime retains the DLL and balances success with MFShutdown.
            unsafe { (runtime.api.startup)(0x0002_0070, 1) },
            "MFStartup",
        )?; // MFSTARTUP_LITE
        runtime.started = true;
        Ok(Rc::new(runtime))
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        if self.started {
            // SAFETY: Startup succeeded and all readers retain Runtime ownership, so they have been released before this final shutdown.
            unsafe {
                (self.api.shutdown)();
            }
        }
        if self.initialized {
            // SAFETY: This Runtime successfully initialized COM on this thread; changed apartment mode never enters this branch.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct Variant(PROPVARIANT);
impl Variant {
    fn zero_position() -> Self {
        let mut value = PROPVARIANT::default();
        value.Anonymous.Anonymous.vt = 20;
        value.Anonymous.Anonymous.Anonymous.hVal = 0;
        Self(value)
    }
}
impl Drop for Variant {
    fn drop(&mut self) {
        // SAFETY: The PROPVARIANT is initialized and owns any SDK-returned payload; it is cleared exactly once.
        unsafe {
            PropVariantClear(&mut self.0);
        }
    }
}

struct Reader {
    playback_target: Option<(u32, u32)>,
    reader: Com,
    _byte_stream: ByteStream,
    _input: Com,
    stream: u32,
    actual_stream: u32,
    source: stream::Source,
    failed: bool,
    format_changed: bool,
    expected_eos: u8,
    eos_streams: Vec<u32>,
    ended: bool,
    next_time: MediaTime,
    video: Option<VideoLayout>,
    audio: Option<AudioFormat>,
    _runtime: Rc<Runtime>,
}

struct ByteStream(Com);
impl Drop for ByteStream {
    fn drop(&mut self) {
        type Close = unsafe extern "system" fn(Raw) -> Hr;
        // SAFETY: IMFByteStream::Close slot 17 is invoked while its owned reference remains live, after Source Reader release.
        unsafe {
            self.0.slot::<Close>(17)(self.0.raw());
        }
    }
}

impl Reader {
    /// Opens a stream and decodes its first unit. None if the file has no such
    /// stream or nothing in it.
    fn start<T>(
        source: stream::Source,
        stream: u32,
        runtime: Rc<Runtime>,
        unit: fn(&mut Self) -> io::Result<Option<T>>,
        target: Option<(u32, u32)>,
    ) -> io::Result<Option<(Self, T)>> {
        let Some(mut reader) = Self::from_source(source, stream, runtime)? else {
            return Ok(None);
        };
        reader.playback_target = target;
        reader.configure()?;
        Ok(unit(&mut reader)?.map(|unit| (reader, unit)))
    }

    fn from_source(
        source: stream::Source,
        stream: u32,
        runtime: Rc<Runtime>,
    ) -> io::Result<Option<Self>> {
        let input = stream::create(source.cursor())?;
        let api = &runtime.api;
        // SAFETY: MFCreateMFByteStreamOnStream borrows the live IStream and returns owned byte-stream output; both guards outlive Reader.
        let byte_stream = ByteStream(Com::create("MFCreateMFByteStreamOnStream", |out| unsafe {
            (api.byte_stream)(input.raw(), out)
        })?);
        // SAFETY: MFCreateAttributes receives an initialized writable out pointer and returns one owned attribute interface.
        let attributes = Com::create("MFCreateAttributes", |out| unsafe {
            (api.attributes)(out, 2)
        })?;
        attributes.set_u32(&MF_SOURCE_READER_DISABLE_DXVA, 1)?;
        attributes.set_u32(&MF_SOURCE_READER_DISCONNECT_MEDIASOURCE_ON_SHUTDOWN, 1)?;
        // SAFETY: MFCreateSourceReaderFromByteStream borrows live byte-stream and attribute interfaces and returns owned output.
        let reader = Com::create("MFCreateSourceReaderFromByteStream", |out| unsafe {
            (api.reader)(byte_stream.0.raw(), attributes.raw(), out)
        })?;
        type Native = unsafe extern "system" fn(Raw, u32, u32, *mut Raw) -> Hr;
        let mut native = ptr::null_mut();
        // SAFETY: IMFSourceReader::GetNativeMediaType slot 5 writes owned output to an initialized pointer for this live reader.
        let hr = unsafe { reader.slot::<Native>(5)(reader.raw(), stream, 0, &mut native) };
        // SAFETY: The non-null SDK output carries one owned reference, including on failure; this guard releases it.
        let native = NonNull::new(native).map(|_| unsafe { Com::owned(native) });
        if hr == NO_STREAM {
            return Ok(None);
        }
        check(hr, "GetNativeMediaType")?;
        let native = native.ok_or_else(|| invalid("system returned a null native type"))?;
        let subtype = native.guid(&MF_MT_SUBTYPE)?;
        let supported = if stream == VIDEO {
            [
                media_guid(u32::from_le_bytes(*b"WMV3")),
                media_guid(u32::from_le_bytes(*b"WVC1")),
            ]
            .iter()
            .any(|guid| same_guid(guid, &subtype))
        } else {
            [media_guid(0x161), media_guid(0x162)]
                .iter()
                .any(|guid| same_guid(guid, &subtype))
        };
        if !supported {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported ASF codec",
            ));
        }
        type Select = unsafe extern "system" fn(Raw, u32, i32) -> Hr;
        check(
            // SAFETY: IMFSourceReader::SetStreamSelection slot 4 accepts the SDK ALL pseudo-index and a Boolean scalar.
            unsafe { reader.slot::<Select>(4)(reader.raw(), ALL, 0) },
            "SetStreamSelection",
        )?;
        check(
            // SAFETY: IMFSourceReader::SetStreamSelection slot 4 accepts the previously validated stream pseudo-index.
            unsafe { reader.slot::<Select>(4)(reader.raw(), stream, 1) },
            "SetStreamSelection",
        )?;
        Ok(Some(Self {
            playback_target: None,
            reader,
            _byte_stream: byte_stream,
            _input: input,
            stream,
            actual_stream: 0,
            source,
            failed: false,
            format_changed: false,
            expected_eos: 1,
            eos_streams: Vec::new(),
            ended: false,
            next_time: MediaTime::default(),
            video: None,
            audio: None,
            _runtime: runtime,
        }))
    }

    fn configure(&mut self) -> io::Result<()> {
        self.configure_output(self.stream)?;
        self.refresh()
    }

    fn configure_output(&self, stream: u32) -> io::Result<()> {
        // SAFETY: MFCreateMediaType writes an owned interface to the initialized out pointer while Runtime keeps its DLL loaded.
        let media = Com::create("MFCreateMediaType", |out| unsafe {
            (self._runtime.api.media_type)(out)
        })?;
        let video = stream == VIDEO;
        media.set_guid(
            &MF_MT_MAJOR_TYPE,
            if video { &VIDEO_GUID } else { &AUDIO_GUID },
        )?;
        media.set_guid(&MF_MT_SUBTYPE, if video { &NV12 } else { &FLOAT })?;
        if !video {
            media.set_u32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 32)?;
        }
        type SetType = unsafe extern "system" fn(Raw, u32, *mut u32, Raw) -> Hr;
        check(
            // SAFETY: IMFSourceReader::SetCurrentMediaType slot 7 borrows the live configured media type only for this call.
            unsafe {
                self.reader.slot::<SetType>(7)(
                    self.reader.raw(),
                    stream,
                    ptr::null_mut(),
                    media.raw(),
                )
            },
            "SetCurrentMediaType",
        )?;
        if video {
            // A decoder without this setting still plays.
            let _ = self.single_threaded_decoder();
        }
        Ok(())
    }

    /// The system WMV decoder changes pictures when several of its worker
    /// threads run beside another decoder: about a third of the runs with its
    /// default number of threads, none with one. One is fast enough for 1080p.
    fn single_threaded_decoder(&self) -> io::Result<()> {
        type Service =
            unsafe extern "system" fn(Raw, u32, *const GUID, *const GUID, *mut Raw) -> Hr;
        // SAFETY: IMFSourceReader::GetServiceForStream slot 11 borrows live GUIDs and writes an owned reference to the initialized out pointer.
        let store = Com::create("GetServiceForStream", |out| unsafe {
            self.reader.slot::<Service>(11)(
                self.reader.raw(),
                VIDEO,
                &NULL_GUID,
                &IID_PROPERTY_STORE,
                out,
            )
        })?;
        let mut value = PROPVARIANT::default();
        value.Anonymous.Anonymous.vt = 3; // VT_I4
        value.Anonymous.Anonymous.Anonymous.lVal = 1;
        type Set = unsafe extern "system" fn(Raw, *const PropertyKey, *const PROPVARIANT) -> Hr;
        check(
            // SAFETY: IPropertyStore::SetValue slot 6 borrows a live key and an initialized VT_I4 value, which owns nothing, for this call.
            unsafe { store.slot::<Set>(6)(store.raw(), &MFPKEY_NUMTHREADSDEC, &value) },
            "IPropertyStore::SetValue(threads)",
        )
    }

    fn current_type(&self) -> io::Result<Com> {
        self.type_for(self.stream)
    }
    fn type_for(&self, stream: u32) -> io::Result<Com> {
        type GetType = unsafe extern "system" fn(Raw, u32, *mut Raw) -> Hr;
        // SAFETY: IMFSourceReader::GetCurrentMediaType slot 6 returns an owned interface to the initialized out pointer.
        Com::create("GetCurrentMediaType", |out| unsafe {
            self.reader.slot::<GetType>(6)(self.reader.raw(), stream, out)
        })
    }

    fn refresh(&mut self) -> io::Result<()> {
        let media = self.current_type()?;
        if self.stream == VIDEO {
            self.video = Some(VideoLayout::parse(&media)?);
        } else {
            self.audio = Some(audio_format(&media)?);
        }
        Ok(())
    }

    fn sample(&mut self) -> io::Result<Option<Com>> {
        if self.ended {
            return Ok(None);
        }
        type ReadSample =
            unsafe extern "system" fn(Raw, u32, u32, *mut u32, *mut u32, *mut i64, *mut Raw) -> Hr;
        for _ in 0..1024 {
            let mut flags = 0;
            let mut timestamp = 0;
            let mut pointer = ptr::null_mut();
            let mut actual = 0;
            // SAFETY: IMFSourceReader::ReadSample slot 9 receives writable stack outputs; returned sample ownership is guarded immediately.
            let hr = unsafe {
                self.reader.slot::<ReadSample>(9)(
                    self.reader.raw(),
                    self.stream,
                    0,
                    &mut actual,
                    &mut flags,
                    &mut timestamp,
                    &mut pointer,
                )
            };
            // SAFETY: A non-null returned sample owns one reference even when the HRESULT fails, so this guard must release it.
            let sample = NonNull::new(pointer).map(|_| unsafe { Com::owned(pointer) });
            self.actual_stream = actual;
            if hr < 0 || flags & 1 != 0 {
                self.failed = true;
                self.ended = true;
            }
            check(hr, "ReadSample")?;
            if flags & 1 != 0 {
                return Err(invalid("system reader reported a stream error"));
            }
            self.ended = flags & 2 != 0;
            self.format_changed |= flags & 0x30 != 0;
            if self.ended && self.stream == ALL && actual < VIDEO {
                if !self.eos_streams.contains(&actual) {
                    self.eos_streams.push(actual);
                }
                // The finished stream stays selected. Deselecting it races the
                // system's read-ahead and sometimes fails the other stream.
                self.ended = self.eos_streams.len() >= usize::from(self.expected_eos);
            }
            if flags & 0x30 != 0 && (self.video.is_some() || self.audio.is_some()) {
                self.refresh()?;
            }
            if sample.is_some() || self.ended {
                return Ok(sample);
            }
        }
        Err(invalid("system reader made no sample progress"))
    }

    fn rewind(&mut self) -> io::Result<()> {
        if self.failed {
            return self.rebuild();
        }
        type Position = unsafe extern "system" fn(Raw, *const GUID, *const PROPVARIANT) -> Hr;
        let zero = Variant::zero_position();
        // SAFETY: IMFSourceReader::SetCurrentPosition slot 8 borrows a live initialized VT_I8 position value for this call.
        let hr = unsafe { self.reader.slot::<Position>(8)(self.reader.raw(), &NULL_GUID, &zero.0) };
        if hr < 0 {
            self.failed = true;
            return self.rebuild();
        }
        self.ended = false;
        self.next_time = MediaTime::default();
        self.eos_streams.clear();
        Ok(())
    }

    fn rebuild(&mut self) -> io::Result<()> {
        let mut reader =
            Self::from_source(self.source.clone(), self.stream, self._runtime.clone())?
                .ok_or_else(|| invalid("ASF stream disappeared during rewind"))?;
        reader.playback_target = self.playback_target;
        if self.video.is_some() || self.audio.is_some() {
            reader.configure()?;
        }
        *self = reader;
        Ok(())
    }

    fn timing(&self, sample: &Com) -> io::Result<FrameTiming> {
        type GetTime = unsafe extern "system" fn(Raw, *mut i64) -> Hr;
        let mut value = 0;
        // SAFETY: IMFSample::GetSampleTime slot 35 writes to a valid i64 while the sample reference remains owned.
        let hr = unsafe { sample.slot::<GetTime>(35)(sample.raw(), &mut value) };
        Ok(FrameTiming {
            pts: if hr >= 0 {
                MediaTime::new(value, 10_000_000)?
            } else {
                self.next_time
            },
            origin: if hr >= 0 {
                TimestampOrigin::File
            } else {
                TimestampOrigin::Inferred
            },
            dts: None,
            scr: None,
        })
    }
}
