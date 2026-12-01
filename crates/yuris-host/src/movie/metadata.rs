use std::io;

use super::{MediaTime, bits::invalid};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ratio {
    numerator: u32,
    denominator: u32,
}

impl Ratio {
    pub fn new(mut numerator: u32, mut denominator: u32) -> io::Result<Self> {
        if numerator == 0 || denominator == 0 {
            return Err(invalid("zero media ratio"));
        }
        let (mut a, mut b) = (numerator, denominator);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        numerator /= a;
        denominator /= a;
        Ok(Self {
            numerator,
            denominator,
        })
    }
    pub fn numerator(self) -> u32 {
        self.numerator
    }
    pub fn denominator(self) -> u32 {
        self.denominator
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMatrix {
    Bt601,
    Bt709,
    Smpte240,
    Other(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorRange {
    Limited,
    Full,
    Other(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoAperture {
    /// Signed 16.16 sample coordinates, including any fractional offset.
    pub x_16: i32,
    pub y_16: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFormat {
    pub width: u32,
    pub height: u32,
    /// Displayed sample width divided by height (SAR).
    pub sample_aspect_ratio: Ratio,
    /// ASF files need not store one.
    pub frame_rate: Option<Ratio>,
    pub frame_rate_code: Option<u8>,
    pub matrix: ColorMatrix,
    pub range: ColorRange,
    /// Optional display rectangle within the decoded surface. Plane data
    /// remains uncropped, preserving fractional offsets and chroma phase.
    pub aperture: Option<VideoAperture>,
}

impl VideoFormat {
    pub(super) fn mpeg(width: u32, height: u32, aspect: u8, rate: u8) -> io::Result<Self> {
        // ISO/IEC 11172-2, 2.4.3.2 and Table D.2. MPEG-1 signals
        // sample HEIGHT/WIDTH; the public interface uses its reciprocal.
        // See also ITU-T H.262, D.9.8, for the MPEG-1/MPEG-2 distinction.
        let pel = [
            0, 10000, 6735, 7031, 7615, 8055, 8437, 8935, 9157, 9815, 10255, 10695, 10950, 11575,
            12015,
        ];
        let denominator = *pel
            .get(usize::from(aspect))
            .filter(|&&n| n != 0)
            .ok_or_else(|| invalid("invalid pixel aspect code"))?;
        let (num, den) = frame_rate(rate)?;
        Ok(Self {
            width,
            height,
            sample_aspect_ratio: Ratio::new(10000, denominator)?,
            frame_rate: Some(Ratio::new(num, den)?),
            frame_rate_code: Some(rate),
            matrix: ColorMatrix::Bt601,
            range: ColorRange::Limited,
            aperture: None,
        })
    }
}

pub(super) fn frame_rate(code: u8) -> io::Result<(u32, u32)> {
    // ISO/IEC 11172-2, 2.4.3.2; ITU-T H.262, Table 6-4.
    match code {
        1 => Ok((24000, 1001)),
        2 => Ok((24, 1)),
        3 => Ok((25, 1)),
        4 => Ok((30000, 1001)),
        5 => Ok((30, 1)),
        6 => Ok((50, 1)),
        7 => Ok((60000, 1001)),
        8 => Ok((60, 1)),
        _ => Err(invalid("invalid frame rate code")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Clone, Debug)]
pub struct MovieMetadata {
    pub video: Option<VideoFormat>,
    pub audio: Option<AudioFormat>,
    /// Earliest stream presentation time. Frames retain their source epoch;
    /// subtract this value to get elapsed movie time without losing A/V offset.
    pub start: MediaTime,
    /// Last presentation time plus unit length, minus start. None when the
    /// container cannot provide a complete duration without decoding.
    pub duration: Option<MediaTime>,
}

pub(super) struct StreamInfo<T> {
    pub format: T,
    pub start: MediaTime,
    pub end: MediaTime,
    /// Added to times inferred before the first time stamp, so that they lead
    /// up to it. None for a stream without one.
    pub lead: Option<MediaTime>,
    units: usize,
}

impl<T> StreamInfo<T> {
    pub fn new(format: T, start: MediaTime, end: MediaTime, lead: Option<MediaTime>) -> Self {
        Self {
            format,
            start,
            end,
            lead,
            units: 1,
        }
    }

    /// Whether the beginning of the stream tells its times.
    pub fn located(&self) -> bool {
        self.lead.is_some() || self.units == 64
    }

    /// Add a unit. The first time stamp also moves the units before it.
    pub fn unit(
        &mut self,
        start: MediaTime,
        end: MediaTime,
        lead: Option<MediaTime>,
    ) -> io::Result<()> {
        self.units += 1;
        if self.lead.is_none()
            && let Some(lead) = lead
        {
            self.lead = Some(lead);
            self.start = self.start.add_units(lead.ticks(), lead.rate())?;
            self.end = self.end.add_units(lead.ticks(), lead.rate())?;
        }
        self.start = self.start.min(start);
        self.end = self.end.max(end);
        Ok(())
    }

    /// Place a stream without time stamps.
    pub fn place(&mut self, start: MediaTime) -> io::Result<()> {
        let (first, last) = (self.start, self.end);
        self.unit(
            first.add_units(start.ticks(), start.rate())?,
            last.add_units(start.ticks(), start.rate())?,
            Some(start),
        )
    }
}

/// BT.601 limited-range Y'CbCr to full-range RGB, with nearest integer
/// rounding and saturation. Keep renderer conversion at this one boundary.
pub fn bt601_limited_rgb(y: u8, cb: u8, cr: u8) -> [u8; 3] {
    let y = i32::from(y) - 16;
    let cb = i32::from(cb) - 128;
    let cr = i32::from(cr) - 128;
    [
        298 * y + 409 * cr,
        298 * y - 100 * cb - 208 * cr,
        298 * y + 516 * cb,
    ]
    .map(|n| ((n + 128) >> 8).clamp(0, 255) as u8)
}
