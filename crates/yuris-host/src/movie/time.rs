use std::cmp::Ordering;
use std::io;
use std::num::NonZeroU64;

use super::bits::invalid;
use super::{Packet, Timestamp};

/// An exact rational number of seconds. Source timestamps retain their native
/// tick rate; inferred times can use a common multiple without rounding.
#[derive(Clone, Copy, Debug)]
pub struct MediaTime {
    ticks: i64,
    rate: NonZeroU64,
}

impl Default for MediaTime {
    fn default() -> Self {
        Self {
            ticks: 0,
            rate: NonZeroU64::MIN,
        }
    }
}

impl MediaTime {
    pub fn new(ticks: i64, rate: u64) -> io::Result<Self> {
        Ok(Self {
            ticks,
            rate: NonZeroU64::new(rate).ok_or_else(|| invalid("zero timestamp rate"))?,
        })
    }

    pub fn ticks(self) -> i64 {
        self.ticks
    }
    pub fn rate(self) -> u64 {
        self.rate.get()
    }

    pub fn add_units(self, ticks: i64, rate: u64) -> io::Result<Self> {
        self.combine(i128::from(ticks), rate)
    }

    pub fn checked_sub(self, other: Self) -> io::Result<Self> {
        self.combine(-i128::from(other.ticks), other.rate())
    }

    fn combine(self, ticks: i128, rate: u64) -> io::Result<Self> {
        if rate == 0 {
            return Err(invalid("zero timestamp rate"));
        }
        let common = (self.rate() / gcd(self.rate(), rate))
            .checked_mul(rate)
            .ok_or_else(|| invalid("timestamp rate overflow"))?;
        let value = i128::from(self.ticks)
            .checked_mul(i128::from(common / self.rate()))
            .and_then(|left| {
                ticks
                    .checked_mul(i128::from(common / rate))
                    .and_then(|right| left.checked_add(right))
            })
            .ok_or_else(|| invalid("timestamp arithmetic overflow"))?;
        let value = i64::try_from(value).map_err(|_| invalid("timestamp overflow"))?;
        Self::new(value, common)
    }

    pub fn milliseconds(self) -> io::Result<i64> {
        i64::try_from(i128::from(self.ticks) * 1000 / i128::from(self.rate()))
            .map_err(|_| invalid("millisecond timestamp overflow"))
    }

    pub(super) fn mpeg(Timestamp(ticks): Timestamp) -> Self {
        Self {
            ticks,
            rate: NonZeroU64::new(90_000).unwrap(),
        }
    }
}

fn gcd(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

impl PartialEq for MediaTime {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for MediaTime {}
impl PartialOrd for MediaTime {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for MediaTime {
    fn cmp(&self, other: &Self) -> Ordering {
        (i128::from(self.ticks) * i128::from(other.rate()))
            .cmp(&(i128::from(other.ticks) * i128::from(self.rate())))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PacketClock {
    pub pts: Option<Timestamp>,
    pub dts: Option<Timestamp>,
    pub scr: Option<Timestamp>,
}

impl From<&Packet> for PacketClock {
    fn from(packet: &Packet) -> Self {
        Self {
            pts: packet.pts,
            dts: packet.dts,
            scr: packet.scr,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimestampOrigin {
    File,
    #[default]
    Inferred,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameTiming {
    pub pts: MediaTime,
    pub origin: TimestampOrigin,
    pub dts: Option<MediaTime>,
    pub scr: Option<MediaTime>,
}

impl FrameTiming {
    pub(super) fn new(clock: Option<PacketClock>, inferred: MediaTime) -> Self {
        let clock = clock.unwrap_or_default();
        Self {
            pts: clock.pts.map_or(inferred, MediaTime::mpeg),
            origin: if clock.pts.is_some() {
                TimestampOrigin::File
            } else {
                TimestampOrigin::Inferred
            },
            dts: clock.dts.map(MediaTime::mpeg),
            scr: clock.scr.map(MediaTime::mpeg),
        }
    }
}
