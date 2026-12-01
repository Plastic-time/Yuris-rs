use std::cmp::Ordering;
use yuris_host::movie::{MediaTime, PacketClock, PacketKind, ProgramStream, Timestamp};
use std::io::Cursor;

#[test]
fn time_keeps_source_units_and_adds_audio_frames_exactly() {
    let time = MediaTime::new(47_911, 90_000).unwrap();
    let next = time.add_units(1152, 44_100).unwrap();
    assert_eq!(next.rate(), 4_410_000);
    assert_eq!(next.ticks(), 47_911 * 49 + 1152 * 100);
    assert_eq!(MediaTime::new(1, 2).unwrap(), MediaTime::new(50_000, 100_000).unwrap());
    assert_eq!(time.cmp(&next), Ordering::Less);
    assert_eq!(next.sub(time).unwrap(), MediaTime::new(1152, 44_100).unwrap());
    assert!(MediaTime::new(1, 0).is_err());
    assert!(MediaTime::new(i64::MAX, 1).unwrap().add_units(1, 1).is_err());
}

#[test]
fn a_packet_clock_preserves_all_three_native_timestamps() {
    let clock = PacketClock { pts: Some(Timestamp(9)), dts: Some(Timestamp(7)), scr: Some(Timestamp(5)) };
    assert_eq!(clock.pts, Some(Timestamp(9)));
    assert_eq!(clock.dts, Some(Timestamp(7)));
    assert_eq!(clock.scr, Some(Timestamp(5)));
    let _ = (PacketKind::Video(0), ProgramStream::new(Cursor::new(Vec::<u8>::new())));
}
